// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2025-2026 Panayotis Katsaloulis

//! The server's log, from where the system keeps it: its journal, or the file that the server writes in where there is none.

use super::App;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::process::Child;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;
use ialos::{Layout, Ui};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Level { Info, Warning, Error }

/// A line as the server writes it: its time, when it has one, its level and the rest. The later lines of a text have neither.
fn parse(line: &str) -> (Option<&str>, Option<Level>, &str) {
    let time = line.strip_prefix('[').and_then(|r| r.split_once("] ")).filter(|(t, _)| t.starts_with(|c: char| c.is_ascii_digit()) && t.contains(':'));
    let Some((time, rest)) = time else { return (None, None, line) };
    let (level, text) = match (rest.strip_prefix("WARNING: "), rest.strip_prefix("ERROR: ")) { (Some(t), _) => (Level::Warning, t), (_, Some(t)) => (Level::Error, t), _ => (Level::Info, rest) };
    (Some(time), Some(level), text)
}

/// How many lines are kept.
const KEPT: usize = 1000;

struct Line { number: u64, time: String, level: Level, text: String }

/// What is written, from the last lines that are there on. It ends when it is dropped.
struct Tail { came: Receiver<(String, String)>, journal: Option<Child> }
impl Drop for Tail { fn drop(&mut self) { if let Some(c) = &mut self.journal { let _ = c.kill(); let _ = c.wait(); } } }

impl Tail {
    fn new() -> Tail {
        let (give, came) = channel();
        #[cfg(all(target_os = "linux", not(feature = "demo")))]
        {
            let mut c = std::process::Command::new("journalctl");
            c.args(["--user", "-u", "keydeck.service", "-n", &KEPT.to_string(), "-f", "-o", "json"]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
            if let Ok(mut c) = c.spawn() {
                let out = c.stdout.take();
                std::thread::spawn(move || for l in out.into_iter().flat_map(|o| BufReader::new(o).lines()).map_while(Result::ok) {
                    if let Some(l) = of_journal(&l) { if give.send(l).is_err() { return; } super::wake(); }
                });
                return Tail { came, journal: Some(c) };
            }
        }
        std::thread::spawn(move || follow_file(give));
        Tail { came, journal: None }
    }
}

#[cfg(all(target_os = "linux", any(test, not(feature = "demo"))))]
/// The time and the text of one of the journal's entries. A text that is not in UTF-8 is a list of bytes there.
fn of_journal(line: &str) -> Option<(String, String)> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    let text = match &v["MESSAGE"] {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(b) => String::from_utf8_lossy(&b.iter().filter_map(|b| b.as_u64().map(|b| b as u8)).collect::<Vec<_>>()).into_owned(),
        _ => return None,
    };
    let at = v["__REALTIME_TIMESTAMP"].as_str()?.parse::<i64>().ok()?;
    let time = chrono::DateTime::from_timestamp_micros(at)?.with_timezone(&chrono::Local).format("%H:%M:%S%.3f").to_string();
    Some((time, text))
}

/// A server that starts again begins its file again.
fn follow_file(give: Sender<(String, String)>) {
    let mut at = 0;
    loop {
        if let Ok(mut f) = std::fs::File::open(crate::get_log_path()) {
            let len = f.metadata().map_or(0, |m| m.len());
            if len < at { at = 0; }
            if len > at && f.seek(SeekFrom::Start(at)).is_ok() {
                let mut r = BufReader::new(f);
                let mut l = vec![];
                // a line that is not whole yet waits for the rest of it
                while r.read_until(b'\n', &mut l).is_ok_and(|n| n > 0) && l.ends_with(b"\n") {
                    at += l.len() as u64;
                    if give.send((String::new(), String::from_utf8_lossy(&l).trim_end().to_string())).is_err() { return; }
                    l.clear();
                }
                super::wake();
            }
        }
        std::thread::sleep(Duration::from_millis(500));
        if give.send((String::new(), String::new())).is_err() { return; } // only to know whether anybody looks
    }
}

pub struct Logs { tail: Tail, lines: Vec<Line>, next: u64, stopped: bool, least: usize, search: String, /// The end was just shown, so it is followed.
    asked: bool }
impl Default for Logs { fn default() -> Logs { Logs { tail: Tail::new(), lines: vec![], next: 0, stopped: false, least: 0, search: String::new(), asked: false } } }

impl Logs {
    fn take(&mut self) {
        while let Ok((time, text)) = self.tail.came.try_recv() {
            if text.is_empty() { continue; }
            let (own, level, rest) = parse(&text);
            // the later lines of a text are as serious as its first
            let level = level.or(self.lines.last().filter(|_| own.is_none() && text.starts_with(' ')).map(|l| l.level)).unwrap_or(Level::Info);
            self.lines.push(Line { number: self.next, time: own.map_or(time, str::to_string), level, text: rest.into() });
            self.next += 1;
        }
        let more = self.lines.len().saturating_sub(KEPT);
        self.lines.drain(..more);
    }
}

/// The parts of a text that are as wide as so many signs, broken after a space where there is one in the second half.
fn parts(t: &str, most: usize) -> Vec<&str> {
    let (mut out, mut from, mut wide, mut space) = (vec![], 0, 0, None);
    for (i, c) in t.char_indices() {
        let w = if c as u32 >= 0x1100 { 2 } else { 1 }; // the signs of the east and the emoji take two places
        if wide + w > most && i > from {
            let to = space.filter(|(_, at)| *at * 2 > most).map_or(i, |(s, _)| s);
            out.push(&t[from..to]);
            wide = t[to..i].chars().map(|c| if c as u32 >= 0x1100 { 2 } else { 1 }).sum();
            (from, space) = (to, None);
        }
        wide += w;
        if c == ' ' { space = Some((i + 1, wide)); }
    }
    out.push(&t[from..]);
    out
}

/// How wide a sign of the log is.
fn sign(ui: &Ui) -> f32 {
    let (t, mut w, mut h) = ("0".repeat(100), 0.0, 0.0);
    let o = ialos::raw::ial_text_opts { style: ialos::raw::IAL_TEXT_MONO as u8, ..Default::default() };
    // SAFETY: the text and the two numbers live through the call
    unsafe { ialos::raw::ial_text_measure(ui.raw(), t.as_ptr().cast(), t.len(), &o, -1.0, &mut w, &mut h) };
    (w / 100.0).max(1.0)
}
/// The place of the time, and what is round it and the text.
const TIME: f32 = 92.0;
const ROUND: f32 = 13.0 + 10.0 + 10.0 + 16.0;

/// How a line looks: a mark at its left and its place, by how serious it is.
pub const SKINS: &str = "
skin log         { layer { fill none; border 1 accent; border-width 0 0 0 3; radius 0; } }
skin log.warning { layer { fill warning/0.08; border 1 warning; border-width 0 0 0 3; radius 0; } }
skin log.error   { layer { fill danger/0.1; border 1 danger; border-width 0 0 0 3; radius 0; } }
";

impl App {
    pub(super) fn show_logs(&mut self, ui: &mut Ui) {
        let Some(mut l) = self.logs.take() else { return };
        let mut open = true;
        ui.dialog("Log", &mut open, |ui| ui.boxed(Layout::column().width(860.0).height(520.0).gap(8.0), |ui| {
            if !l.stopped { l.take(); }
            let least = [Level::Info, Level::Warning, Level::Error][l.least];
            let want = l.search.to_lowercase();
            let shown: Vec<&Line> = l.lines.iter().filter(|x| x.level >= least && (want.is_empty() || x.text.to_lowercase().contains(&want) || x.time.contains(&want))).collect();
            let (mut clear, mut copy) = (false, false);
            let n = (shown.len(), l.lines.len());
            let end = ui.at_end("lines");
            // a long line is on several rows, all as high as one
            let width = match ui.area("lines").0 { w if w > 0.0 => w, _ => 860.0 };
            let most = (((width - TIME - ROUND) / sign(ui)) as usize).max(10);
            let rows: Vec<(u64, &Line, &str)> = shown.iter().flat_map(|x| parts(&x.text, most).into_iter().enumerate().map(|(i, t)| (i as u64, *x, t))).collect();
            let mut last = false;
            let (error, warning) = (super::token(ui, "danger2"), super::token(ui, "warning"));
            ui.boxed(Layout::column().fill(), |ui| {
                if rows.is_empty() { ui.caption(if l.lines.is_empty() { "Nothing yet" } else { "No line is like this" }); }
                ui.list("lines", &rows).row_height(28.0).show(|r| r.1.number << 20 | r.0, |ui, (i, x, t)| {
                let (skin, color) = match x.level { Level::Error => ("log.error", Some(error)), Level::Warning => ("log.warning", Some(warning)), Level::Info => ("log", None) };
                ui.boxed(Layout::row().fill().gap(10.0).pads([0.0, 10.0, 0.0, 13.0]).skin(skin), |ui| {
                    ui.boxed(Layout::row().width(TIME), |ui| if *i == 0 { ui.caption(&x.time) });
                    ui.text(t, ialos::TextOptions { style: ialos::TextStyle::Mono, max_lines: 1, color, ..Default::default() });
                });
            }); });
            ui.row(|ui| {
                ui.segmented("least", &["All", "Warnings", "Errors"], &mut l.least);
                let r = ui.input("search", &mut l.search).placeholder("Search").icon("search").show();
                self.form.note(r.focused);
                if !end && !rows.is_empty() { last = ui.icon_button("chevron-down", "To the end").clicked(); }
                if ui.icon_button(if l.stopped { "play" } else { "pause" }, if l.stopped { "Go on" } else { "Stop here" }).clicked() { l.stopped = !l.stopped; }
                copy = ui.icon_button("copy", "Copy").clicked();
                clear = ui.icon_button("trash", "Clear").clicked();
                ui.caption(format!("{} of {}", n.0, n.1));
            });
            // it stays at the end while the user is there
            if (end || last || !l.asked) && !rows.is_empty() { ui.scroll_to("lines", (rows.len() - 1) as f32 * 28.0, 28.0); l.asked = true; }
            if copy { let t: String = shown.iter().map(|x| format!("[{}] {}\n", x.time, x.text)).collect(); ui.copy(&t); }
            if clear { l.lines.clear(); }
        }));
        if open { self.logs = Some(l); }
    }
}

#[cfg(test)]
mod tests {
    use super::{parse, parts, Level};
    #[test]
    fn long_lines() {
        assert_eq!(parts("short", 10), ["short"]);
        assert_eq!(parts("", 10), [""]);
        assert_eq!(parts("one two three four", 10), ["one two ", "three four"]);
        assert_eq!(parts("0123456789abcdefghijXY", 10), ["0123456789", "abcdefghij", "XY"], "with no space");
        assert_eq!(parts("\u{3b1}\u{3b2}\u{3b3}", 2), ["\u{3b1}\u{3b2}", "\u{3b3}"]);
        let t = "ERROR of a \u{1f600} longer kind, /with/a/path/that/has/no/space/in/it and more";
        for n in 2..80 { let p = parts(t, n); assert!(p.concat() == t && p.iter().all(|p| p.chars().count() <= n), "{n}: {p:?}"); }
    }
    #[test]
    fn lines() {
        assert_eq!(parse("[03:58:10.797] Starting"), (Some("03:58:10.797"), Some(Level::Info), "Starting"));
        assert_eq!(parse("[03:58:10.797] ERROR: a [b] c"), (Some("03:58:10.797"), Some(Level::Error), "a [b] c"));
        assert_eq!(parse("[03:58:10.797] WARNING: w"), (Some("03:58:10.797"), Some(Level::Warning), "w"));
        assert_eq!(parse("[0123456789AB] Button"), (None, None, "[0123456789AB] Button"));
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn entries_of_the_journal() {
        let (_, t) = super::of_journal(r#"{"MESSAGE":"[03:58:10.797] Starting","__REALTIME_TIMESTAMP":"1766455090797000"}"#).unwrap();
        assert_eq!(t, "[03:58:10.797] Starting");
        assert_eq!(super::of_journal(r#"{"MESSAGE":[111,107,255],"__REALTIME_TIMESTAMP":"1"}"#).unwrap().1, "ok\u{fffd}");
        assert!(super::of_journal(r#"{"MESSAGE":null}"#).is_none() && super::of_journal("-- No entries --").is_none());
    }
}
