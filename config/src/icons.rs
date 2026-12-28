// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2025-2026 Panayotis Katsaloulis

//! The icons' folder: what is in it, new ones, those that nothing uses; and the icons of the installed programs.

use crate::{ButtonConfig, KeyDeckConf};
use image::{DynamicImage, RgbaImage};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub const ENDINGS: [&str; 7] = ["png", "jpg", "jpeg", "gif", "bmp", "svg", "webp"];

fn is_picture(p: &Path) -> bool { p.extension().and_then(|e| e.to_str()).is_some_and(|e| ENDINGS.contains(&e.to_lowercase().as_str())) }

/// Whether the server can draw it as it is; what is added is made so.
pub fn on_a_deck(name: &str) -> bool { let n = name.to_lowercase(); [".png", ".jpg", ".jpeg"].iter().any(|e| n.ends_with(e)) }

/// The names of the pictures in the folder, sorted.
pub fn list(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.is_file() && is_picture(p)).filter_map(|p| Some(p.file_name()?.to_str()?.to_string())).collect();
    v.sort_by_key(|n| n.to_lowercase());
    v
}

/// Puts a picture in the folder as a PNG (as it is, when it is a PNG or a JPEG) under a name of its own, which it gives.
pub fn add(dir: &Path, from: &Path, name: Option<&str>) -> Result<String, String> {
    let img = load_picture(from)?; // what cannot be drawn is not taken
    std::fs::create_dir_all(dir).map_err(|e| format!("Failed to create {}: {e}", dir.display()))?;
    let base = name.or_else(|| from.file_stem()?.to_str()).unwrap_or("icon");
    let mut base: String = base.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    if base.is_empty() { base = "icon".into(); }
    let kept = from.extension().and_then(|e| e.to_str()).map(str::to_lowercase).filter(|e| matches!(e.as_str(), "png" | "jpg" | "jpeg"));
    let ext = kept.as_deref().unwrap_or("png");
    for i in 1.. {
        let name = if i == 1 { format!("{base}.{ext}") } else { format!("{base}_{i}.{ext}") };
        let to = dir.join(&name);
        // the name is taken by making the file, so that nothing is ever written over
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&to) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Failed to save {}: {e}", to.display())),
            Ok(_) => {
                let r = if kept.is_some() { std::fs::copy(from, &to).map(|_| ()).map_err(|e| e.to_string()) }
                        else { img.save_with_format(&to, image::ImageFormat::Png).map_err(|e| e.to_string()) };
                return match r {
                    Ok(()) => Ok(name),
                    Err(e) => { let _ = std::fs::remove_file(&to); Err(format!("Failed to save {}: {e}", to.display())) }
                };
            }
        }
    }
    unreachable!("the numbers do not end")
}

/// What a clean-up would do with each icon.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage { pub unused: Vec<String>, pub in_use: Vec<String>, pub protected: Vec<String> }

pub fn usage(dir: &Path, conf: &KeyDeckConf) -> Usage {
    let used = used(conf);
    let varying: Vec<_> = used.iter().filter_map(|n| crate::dynamic_params::varying(n)).collect();
    let keep: Vec<glob::Pattern> = conf.protected_icons.iter().flatten().filter_map(|p| glob::Pattern::new(p).ok()).collect();
    let mut u = Usage::default();
    for i in list(dir) {
        if used.contains(i.as_str()) || varying.iter().any(|p| p.is_match(&i)) { u.in_use.push(i) } else if keep.iter().any(|p| p.matches(&i)) { u.protected.push(i) } else { u.unused.push(i) }
    }
    u
}

fn used(conf: &KeyDeckConf) -> HashSet<&str> {
    let pages = conf.templates.iter().flat_map(|t| t.values()).chain(conf.page_groups.values().flat_map(|g| g.pages.values()));
    pages.flat_map(|p| p.buttons.values()).filter_map(|b| match b { ButtonConfig::Detailed(b) => b.icon.as_deref(), ButtonConfig::Template(_) => None })
        .chain(conf.buttons.iter().flat_map(|b| b.values()).filter_map(|b| b.icon.as_deref()))
        // a name may have a folder before it
        .map(|i| i.rsplit(['/', '\\']).next().unwrap_or(i)).collect()
}

/// Deletes these icons, those of them that `conf` still does not use. How many went, and what did not.
pub fn delete_unused(dir: &Path, conf: &KeyDeckConf, names: &[String]) -> (usize, Vec<String>) {
    let now: HashSet<String> = usage(dir, conf).unused.into_iter().collect();
    let (mut gone, mut kept) = (0, vec![]);
    for n in names.iter().filter(|n| now.contains(*n)) {
        match std::fs::remove_file(dir.join(n)) { Ok(()) => gone += 1, Err(e) => kept.push(format!("{n}: {e}")) }
    }
    (gone, kept)
}

/// An installed program and the file of its icon.
#[derive(Clone, Debug)]
pub struct Program { pub name: String, pub icon: PathBuf }

/// Slow the first time: for a thread.
pub fn programs() -> Result<Vec<Program>, String> {
    #[cfg(target_os = "linux")]
    use crate::linux_icon_finder::find_applications;
    #[cfg(target_os = "macos")]
    use crate::macos_icon_finder::find_applications;
    #[cfg(target_os = "windows")]
    use crate::windows_icon_finder::find_applications;
    let mut v: Vec<Program> = find_applications()?.into_iter().map(|a| Program { name: a.name, icon: a.icon_path.into() }).collect();
    v.sort_by_key(|p| p.name.to_lowercase());
    Ok(v)
}

/// The most that is read of a picture's file and the most pixels made of it: an icon, not a poster.
const MOST_BYTES: u64 = 32 << 20;
const SVG_SIDE: f32 = 256.0;

/// A picture of any kind that an icon may be (PNG, JPEG, BMP, GIF, WebP, SVG), known by what is in it.
pub fn load_picture(path: &Path) -> Result<DynamicImage, String> {
    let bad = |e: String| format!("Error while opening image {}: {e}", path.display());
    #[cfg(target_os = "windows")]
    if crate::windows_icon_finder::is_pe_file(path) { return crate::windows_icon_finder::icon_from_pe(path).map_err(bad); }
    let size = std::fs::metadata(path).map_err(|e| bad(e.to_string()))?.len();
    if size > MOST_BYTES { return Err(bad(format!("{size} bytes are too many"))); }
    let data = std::fs::read(path).map_err(|e| bad(e.to_string()))?;
    decode(&data).map_err(bad)
}

pub fn decode(data: &[u8]) -> Result<DynamicImage, String> {
    let head = String::from_utf8_lossy(&data[..data.len().min(1024)]);
    if head.contains("<svg") || head.trim_start().starts_with("<?xml") { return svg(data); }
    let mut r = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format().map_err(|e| e.to_string())?;
    let mut most = image::Limits::default();
    (most.max_image_width, most.max_image_height) = (Some(8192), Some(8192));
    r.limits(most);
    let img = r.decode().map_err(|e| e.to_string())?;
    if img.width() == 0 || img.height() == 0 { return Err("it is empty".into()); }
    Ok(img)
}

fn svg(data: &[u8]) -> Result<DynamicImage, String> {
    use resvg::{tiny_skia, usvg};
    let tree = usvg::Tree::from_data(data, &usvg::Options::default()).map_err(|e| e.to_string())?;
    let s = tree.size();
    let k = SVG_SIDE / s.width().max(s.height());
    let (w, h) = (((s.width() * k) as u32).max(1), ((s.height() * k) as u32).max(1));
    let mut px = tiny_skia::Pixmap::new(w, h).ok_or("it is empty")?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut px.as_mut());
    let rgba = px.pixels().iter().flat_map(|p| { let c = p.demultiply(); [c.red(), c.green(), c.blue(), c.alpha()] }).collect();
    RgbaImage::from_raw(w, h, rgba).map(DynamicImage::ImageRgba8).ok_or_else(|| "it is empty".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder::folder;

    #[test]
    fn pictures_by_what_is_in_them() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="20"><rect width="10" height="20" fill="#ff0000"/></svg>"##;
        let i = decode(svg).unwrap().to_rgba8();
        assert_eq!((i.dimensions(), i.get_pixel(5, 5).0), ((128, 256), [255, 0, 0, 255]));
        assert!(decode(b"").is_err());
        assert!(decode(b"<svg").is_err());
    }

    #[test]
    fn icons_added_used_and_cleaned() {
        let d = folder("icons");
        let out = folder("icons-from");
        let svg = out.join("My icon!.svg");
        std::fs::write(&svg, r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8"/></svg>"#).unwrap();
        assert_eq!(add(&d, &svg, None).unwrap(), "My_icon_.png", "what is not PNG or JPEG becomes PNG");
        assert_eq!(add(&d, &svg, None).unwrap(), "My_icon__2.png");
        assert_eq!(add(&d, &svg, Some("fire fox")).unwrap(), "fire_fox.png");
        std::fs::write(out.join("no.png"), "not a picture").unwrap();
        assert!(add(&d, &out.join("no.png"), None).is_err());
        let conf: KeyDeckConf = serde_yaml_ng::from_str("protected_icons: ['fire*']\ndefault: {Main: {button1: {icon: My_icon_.png}}}").unwrap();
        let u = usage(&d, &conf);
        assert_eq!((u.unused.as_slice(), u.in_use.as_slice(), u.protected.as_slice()), (&["My_icon__2.png".to_string()][..], &["My_icon_.png".to_string()][..], &["fire_fox.png".to_string()][..]));
        let all: Vec<String> = list(&d);
        assert_eq!(delete_unused(&d, &conf, &all).0, 1, "never one that is used or protected");
        assert_eq!(list(&d).len(), 2);
    }
}

#[cfg(all(test, target_os = "windows"))]
mod windows_tests {
    use super::*;
    #[test]
    fn an_icon_from_a_program() {
        let root = std::path::PathBuf::from(std::env::var("SystemRoot").unwrap());
        let from = [root.join("notepad.exe"), root.join("system32/notepad.exe"), root.join("explorer.exe")].into_iter().find(|p| load_picture(p).is_ok()).expect("a program with an icon");
        let dir = std::env::temp_dir().join(format!("keydeck-test-{}-pe", std::process::id()));
        let name = super::add(&dir, &from, Some("notepad")).unwrap();
        assert_eq!(name, "notepad.png");
        assert!(load_picture(&dir.join(name)).is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
