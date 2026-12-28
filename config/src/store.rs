// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Panayotis Katsaloulis

//! The configuration's file. It is replaced whole, the one before it kept beside it.

use crate::{get_config_dir, get_config_path, KeyDeckConf, Pages};
use std::fs;
use std::path::Path;

/// How many earlier files are kept.
const KEPT: usize = 10;

/// The configuration as it is written, nothing inherited put in its place. No file, or an empty one: a new one.
pub fn read() -> Result<KeyDeckConf, String> { read_at(&get_config_path()) }

pub fn read_at(path: &Path) -> Result<KeyDeckConf, String> {
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("Failed to read {}: {e}", path.display())),
    };
    let mut conf = if text.trim().is_empty() { KeyDeckConf::default() } else {
        serde_path_to_error::deserialize(serde_yaml_ng::Deserializer::from_str(&text))
            .map_err(|e| format!("Error in {}\nat {}: {}", path.display(), e.path().to_string(), e.into_inner()))?
    };
    conf.migrate_legacy_window_name();
    if conf.page_groups.is_empty() { conf.page_groups.insert("default".into(), Pages::with_main_page()); }
    Ok(conf)
}

pub fn text(conf: &KeyDeckConf) -> Result<String, String> { serde_yaml_ng::to_string(conf).map_err(|e| format!("The configuration cannot be written: {e}")) }

/// Saves a configuration that the server can run; what it cannot is refused and the file stays as it was. Gives it as
/// the server runs it.
pub fn save(conf: &KeyDeckConf) -> Result<KeyDeckConf, String> { save_at(&get_config_dir(), conf) }

pub fn save_at(dir: &Path, conf: &KeyDeckConf) -> Result<KeyDeckConf, String> {
    let text = text(conf)?;
    // what is read back is what counts: the file must say what the window shows
    let again: KeyDeckConf = serde_yaml_ng::from_str(&text).map_err(|e| format!("The configuration would not be read back: {e}"))?;
    let ready = crate::pages::KeyDeckConfLoader::resolve(again)?;
    let fail = |what: &str, e: std::io::Error| format!("Failed to {what} in {}: {e}", dir.display());
    fs::create_dir_all(dir).map_err(|e| fail("make the folder", e))?;
    let path = dir.join("config.yaml");
    if path.exists() {
        // through a link too: the backup is a file of its own
        let name = chrono::Local::now().format("config.%Y%m%d_%H%M%S.yaml").to_string();
        fs::copy(&path, dir.join(name)).map_err(|e| fail("keep the earlier configuration", e))?;
    }
    crate::utils::replace(&path, text.as_bytes()).map_err(|e| fail("save the configuration", e))?;
    prune(dir);
    Ok(ready)
}

/// What was changed in the window and not applied, for the next time it opens; `None`: nothing. It says over which file it was made.
pub fn keep_draft(text: Option<&str>) {
    let path = get_config_dir().join(DRAFT);
    let done = match text { Some(t) => crate::utils::replace(&path, format!("# {:016x}\n{t}", mark()).as_bytes()), None => match fs::remove_file(&path) { Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()), r => r } };
    if let Err(e) = done { error_log!("What is not applied yet was not kept: {}", e); }
}
/// It, and whether the configuration's file is still the one that it was made over.
pub fn draft() -> Option<(KeyDeckConf, bool)> {
    let t = fs::read_to_string(get_config_dir().join(DRAFT)).ok()?;
    let (first, rest) = t.split_once('\n')?;
    match serde_yaml_ng::from_str(rest) {
        Ok(c) => Some((c, first == format!("# {:016x}", mark()))),
        Err(e) => { error_log!("What was not applied cannot be read: {}", e); None }
    }
}
pub const DRAFT: &str = ".draft.yaml";
/// The configuration's file in a number (FNV-1a).
fn mark() -> u64 { fs::read(get_config_path()).unwrap_or_default().iter().fold(0xcbf29ce484222325, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3)) }

/// Whether a name is that of an earlier configuration: `config.<date>_<time>.yaml`.
pub fn is_earlier(name: &str) -> bool {
    name.strip_prefix("config.").and_then(|n| n.strip_suffix(".yaml")).is_some_and(|n| n.len() == 15 && n.chars().enumerate().all(|(i, c)| if i == 8 { c == '_' } else { c.is_ascii_digit() }))
}

/// The names sort by their date, so the oldest are the first.
fn prune(dir: &Path) {
    let mut v: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name()).filter(|n| n.to_str().is_some_and(is_earlier)).collect();
    v.sort();
    for n in v.iter().rev().skip(KEPT) { let _ = fs::remove_file(dir.join(n)); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder::folder;

    #[cfg(unix)]
    #[test]
    fn who_may_read_it_stays() {
        use std::os::unix::fs::PermissionsExt;
        let d = folder("mode");
        let p = d.join("config.yaml");
        fs::write(&p, "a").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        crate::utils::replace(&p, b"b").unwrap();
        assert_eq!((fs::read_to_string(&p).unwrap().as_str(), fs::metadata(&p).unwrap().permissions().mode() & 0o777), ("b", 0o600));
    }

    const CONF: &str = "templates:\n  T:\n    button3: {text: three}\ncolors: {bg: '0x000000'}\nmacros:\n  M: {params: {b: '1', a: '2'}, actions: [{key: '${b}'}]}\ntick_time: 2.0\nbrightness: 80\ndefault:\n  Main:\n    inherits: [T]\n    button10: go\n    button2: {actions: [{macro: M, b: x, a: y}, {try: [{fail: null}], else: [{auto_jump: null}]}, {refresh: dynamic}]}\n    button1: {text: one}\n";

    #[test]
    fn saving_twice_gives_the_same_file() {
        let d = folder("same");
        let conf: KeyDeckConf = serde_yaml_ng::from_str(CONF).unwrap();
        let ready = save_at(&d, &conf).unwrap();
        assert!(ready.page_groups["default"].pages["Main"].buttons.contains_key("button3"), "the server gets what is inherited");
        let one = fs::read_to_string(d.join("config.yaml")).unwrap();
        assert!(!one.contains("button3: \n") && one.matches("button3").count() == 1, "the file does not");
        let at = |k: &str| one.find(k).unwrap();
        assert!(at("button1:") < at("button2:") && at("button2:") < at("button10:"), "by number:\n{one}");
        assert!(at("b: x") < at("a: y"), "a call's parameters stay in order");
        for _ in 0..5 {
            save_at(&d, &read_at(&d.join("config.yaml")).unwrap()).unwrap();
            assert_eq!(fs::read_to_string(d.join("config.yaml")).unwrap(), one);
        }
    }

    #[test]
    fn what_the_engine_cannot_run_is_not_saved() {
        let d = folder("refused");
        let mut conf: KeyDeckConf = serde_yaml_ng::from_str(CONF).unwrap();
        save_at(&d, &conf).unwrap();
        let before = fs::read_to_string(d.join("config.yaml")).unwrap();
        conf.templates.as_mut().unwrap().clear();
        assert!(save_at(&d, &conf).unwrap_err().contains("'T' not found"));
        conf = serde_yaml_ng::from_str(CONF).unwrap();
        conf.tick_time = f64::NAN;
        assert!(save_at(&d, &conf).is_err());
        assert_eq!(fs::read_to_string(d.join("config.yaml")).unwrap(), before);
    }

    #[test]
    fn earlier_files_are_kept_up_to_ten_and_nothing_else_goes() {
        let d = folder("kept");
        for i in 10..30 { fs::write(d.join(format!("config.202601{i}_000000.yaml")), "").unwrap(); }
        fs::write(d.join("config.mine.yaml"), "").unwrap();
        save_at(&d, &read_at(&d.join("none.yaml")).unwrap()).unwrap();
        let n = |f: &dyn Fn(&str) -> bool| fs::read_dir(&d).unwrap().filter(|e| f(e.as_ref().unwrap().file_name().to_str().unwrap())).count();
        assert_eq!(n(&is_earlier), 10);
        assert!(d.join("config.20260129_000000.yaml").exists() && d.join("config.mine.yaml").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_stays_a_link() {
        let (d, other) = (folder("link"), folder("link-to"));
        fs::write(other.join("real.yaml"), "tick_time: 5.0\n").unwrap();
        std::os::unix::fs::symlink(other.join("real.yaml"), d.join("config.yaml")).unwrap();
        save_at(&d, &read_at(&d.join("config.yaml")).unwrap()).unwrap();
        assert!(fs::symlink_metadata(d.join("config.yaml")).unwrap().is_symlink());
        assert!(fs::read_to_string(other.join("real.yaml")).unwrap().contains("tick_time: 5.0"));
    }

    #[test]
    fn a_broken_file_says_where() {
        let d = folder("broken");
        fs::write(d.join("config.yaml"), "default:\n  Main:\n    button1: {txt: 1}\n").unwrap();
        assert!(read_at(&d.join("config.yaml")).unwrap_err().contains("config.yaml"));
    }
}
