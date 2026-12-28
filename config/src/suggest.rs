// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2025-2026 Panayotis Katsaloulis

//! The field of a button's text: what may follow a `$`, `${...` or `:` is offered under it.

use super::fields::Form;
use ialos::Ui;
use std::sync::LazyLock;

static EMOJI: LazyLock<Vec<(&str, &str)>> = LazyLock::new(|| include_str!("emoji.txt").lines().filter_map(|l| l.split_once(' ')).collect());
const TIMES: [(&str, &str); 6] = [("%H:%M", "24 hours"), ("%I:%M %p", "12 hours"), ("%H:%M:%S", "with seconds"), ("%Y-%m-%d", "date"), ("%d/%m/%Y", "date"), ("%a %b %d", "day and month")];
const SYSTEM: [(&str, &str); 6] = [("cpumax", "the busiest core, %"), ("cpuavg", "all cores, %"), ("ram", "memory used, %"), ("tempcpu", "processor, C"), ("tempgpu", "graphics, C"), ("tempnvme", "disk, C")];
const KINDS: [(&str, &str); 5] = [("service", "what a service says"), ("time", "date and time"), ("system", "the machine"), ("var", "a context variable"), ("env", "an environment variable")];
/// So many are offered; more letters find the rest.
const MOST: usize = 40;

#[derive(Clone, Debug, PartialEq)]
pub struct Offer { pub shown: String, pub about: String, /// What it writes.
    pub text: String, /// There is more to choose after it.
    pub more: bool }
#[derive(Clone, Debug, PartialEq)]
pub struct Suggest { key: String, /// The bytes that a choice replaces.
    from: usize, to: usize, offers: Vec<Offer>, at: usize, /// There are more than these.
    rest: bool }
impl Suggest {
    fn new(key: &str, t: &str, caret: usize, services: &[String]) -> Option<Suggest> {
        let (from, mut offers) = offers(t, caret, services)?;
        let rest = offers.len() > MOST;
        offers.truncate(MOST);
        Some(Suggest { key: key.into(), from, to: caret, offers, at: 0, rest })
    }
}

/// What may be written at the caret, and from where.
pub fn offers(t: &str, caret: usize, services: &[String]) -> Option<(usize, Vec<Offer>)> {
    let before = t.get(..caret)?;
    let offer = |shown: &str, about: &str, text: String, more| Offer { shown: shown.into(), about: about.into(), text, more };
    // after `$`, `${` or `$name:` and `${name:`
    if let Some(d) = before.rfind('$') {
        let said = before[d + 1..].trim_start_matches('{');
        if !said.contains(['}', ' ']) || said.starts_with("time:") && !said.contains('}') {
            let v: Vec<Offer> = match said.split_once(':') {
                None => KINDS.iter().filter(|(k, _)| k.contains(&said.to_lowercase())).map(|(k, a)| offer(k, a, format!("${{{k}:"), true)).collect(),
                Some((kind, word)) => {
                    let w = word.to_lowercase();
                    let env;
                    let of: Vec<(&str, &str)> = match kind {
                        "service" => services.iter().map(|s| (s.as_str(), "service")).collect(),
                        "time" => TIMES.to_vec(),
                        "system" => SYSTEM.to_vec(),
                        "env" => { env = { let mut v: Vec<String> = std::env::vars_os().filter_map(|(k, _)| k.into_string().ok()).collect(); v.sort(); v }; env.iter().map(|s| (s.as_str(), "")).collect() }
                        _ => vec![],
                    };
                    of.into_iter().filter(|(n, _)| n.to_lowercase().contains(&w)).map(|(n, a)| offer(n, a, format!("${{{kind}:{n}}}"), false)).take(MOST + 1).collect()
                }
            };
            return (!v.is_empty()).then_some((d, v));
        }
    }
    let c = before.rfind(':')?;
    let word = before[c + 1..].to_lowercase();
    // a letter after it, and before it nothing, a space, a new line or another emoji: not 10:30, nor CPU:a
    let left = &before[..c];
    let apart = left.is_empty() || left.ends_with(char::is_whitespace) || left.ends_with("\\n") || left.ends_with(|c: char| c as u32 >= 0x203c);
    if !apart || !word.starts_with(char::is_alphabetic) || !word.chars().all(|c| c.is_alphanumeric() || c == '_') { return None; }
    let v: Vec<Offer> = EMOJI.iter().filter(|(_, n)| n.contains(&word)).take(MOST + 1).map(|(e, n)| offer(e, n, e.to_string(), false)).collect();
    (!v.is_empty()).then_some((c, v))
}

/// True when the text changed.
pub fn field(ui: &mut Ui, form: &mut Form, key: &str, t: &mut String, hint: &str) -> bool {
    let mut take = None;
    // the keys of the list, before the field gets them
    if let Some(s) = form.suggest.as_mut().filter(|s| s.key == key) {
        if ui.key("Down", ialos::Mod::NONE) { s.at = (s.at + 1) % s.offers.len(); ui.scroll_to("offers", s.at as f32 * 34.0, 34.0); }
        if ui.key("Up", ialos::Mod::NONE) { s.at = (s.at + s.offers.len() - 1) % s.offers.len(); }
        if ui.key("Return", ialos::Mod::NONE) || ui.key("Tab", ialos::Mod::NONE) { take = Some(s.at); }
        if ui.key("Escape", ialos::Mod::NONE) { form.suggest = None; }
    }
    let r = ui.input(key, t).placeholder(hint).show();
    form.note(r.focused);
    let mut changed = r.changed;
    if r.changed {
        form.suggest = Suggest::new(key, t, ui.caret(key), &form.services);
    }
    let Some(s) = form.suggest.clone().filter(|s| s.key == key) else { return changed };
    let mut open = true;
    ui.popover(key, &mut open, |ui| ui.boxed(ialos::Layout::column().width(300.0).height((s.offers.len() as f32 * 34.0).min(238.0)).gap(0.0), |ui| ui.scroll("offers", |ui| {
        for (i, o) in s.offers.iter().enumerate() {
            if ui.pressable(&format!("{} {}", o.shown, o.about), i == s.at, |ui| { ui.label(&o.shown); ui.spacer(); ui.caption(&o.about); }) { take = Some(i); }
        }
        if s.rest { ui.caption("There are more: keep typing"); }
    })));
    if !open && take.is_none() { form.suggest = None; }
    if let Some(o) = take.and_then(|i| s.offers.get(i)) {
        if t.is_char_boundary(s.from) && t.is_char_boundary(s.to) && s.from <= s.to {
            // what was already closed is not closed twice
            let end = s.to + (o.text.ends_with('}') && t[s.to..].starts_with('}')) as usize;
            t.replace_range(s.from..end, &o.text);
            let caret = s.from + o.text.len();
            ui.select_text(key, caret..caret);
            form.suggest = if o.more { Suggest::new(key, t, caret, &form.services) } else { None };
            changed = true;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(t: &str) -> Option<(usize, Vec<String>)> { offers(t, t.len(), &["cpu".into(), "net".into()]).map(|(f, o)| (f, o.into_iter().map(|o| o.text).collect())) }

    #[test]
    fn what_is_offered() {
        assert_eq!(at("a $").unwrap().1.len(), KINDS.len());
        assert_eq!(at("$ser").unwrap(), (0, vec!["${service:".into()]));
        assert_eq!(at("x ${service:c").unwrap(), (2, vec!["${service:cpu}".into()]));
        assert_eq!(at("$time:%H:%M:").unwrap().1, ["${time:%H:%M:%S}"]);
        assert_eq!(at("${time:%a %b").unwrap().1, ["${time:%a %b %d}"]);
        assert_eq!(at("${service:cpu} "), None);
        assert_eq!(at("10:30"), None);
        assert!(at("go :smil").unwrap().1.len() > 3);
        assert!(at("go :s").unwrap().1.len() > 3, "from one letter on");
        for t in [":s", "CPU\\n:s", "\u{1f600}:s", "\u{2764}\u{fe0f}:s"] { assert!(at(t).is_some(), "{t}"); }
        for t in [":", "CPU:", "CPU: ", "CPU: 4", "CPU:a", "10:3", "10:a", "at :3"] { assert_eq!(at(t), None, "{t}"); }
        assert_eq!(offers("\u{3b1}$", 1, &[]), None, "a place inside a letter");
    }
}
