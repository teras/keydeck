// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Panayotis Katsaloulis

//! The pictures that the window shows, drawn or read on a thread of their own, by what is on them.

use crate::render::{self, Colors, Visual};
use crate::PressEffectConfig;
use ialos::Image;
use image::RgbaImage;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};

#[derive(Clone)]
pub enum Wanted {
    Button { visual: Box<Visual>, size: (u32, u32), effect: Option<PressEffectConfig>, colors: Colors },
    File(PathBuf),
}

enum State { Coming, /// It cannot be drawn.
    None, Here(Image) }

pub struct Pictures { /// What each place showed last, by its key.
    last: HashMap<String, String>, known: HashMap<String, (State, u64)>, ask: Option<Sender<(String, Wanted)>>, came: Receiver<(String, Option<RgbaImage>)>, frame: u64, /// Not shown any more; freed when the frame that had them is drawn.
    old: Vec<(u64, Image)> }

impl Default for Pictures {
    fn default() -> Self {
        let ((ask, wanted), (give, came)) = (channel::<(String, Wanted)>(), channel());
        std::thread::spawn(move || for (k, w) in wanted {
            // whatever is in a file, it is only a picture that is missing
            let i = std::panic::catch_unwind(|| draw(w)).ok().flatten();
            if give.send((k, i)).is_err() { return; }
            super::wake();
        });
        Pictures { last: HashMap::new(), known: HashMap::new(), ask: Some(ask), came, frame: 0, old: vec![] }
    }
}

fn draw(w: Wanted) -> Option<RgbaImage> {
    match w {
        Wanted::File(p) => Some(crate::icons::load_picture(&p).ok()?.thumbnail(64, 64).to_rgba8()),
        Wanted::Button { visual, size, effect, colors } => {
            let c = visual.canvas(size, effect.as_ref(), Some(&crate::get_icon_dir_path()), &colors)
                .or_else(|_| Visual { icon: None, ..*visual }.canvas(size, effect.as_ref(), None, &colors)).ok()?;
            let i = match &effect { Some(e) => render::with_effect(&c, size, e, false, &colors), None => c };
            // a device has black where nothing is
            let mut ground = RgbaImage::from_pixel(i.width(), i.height(), image::Rgba([0, 0, 0, 255]));
            image::imageops::overlay(&mut ground, &i, 0, 0);
            Some(ground)
        }
    }
}

/// So many are kept that were not shown lately.
const KEPT: usize = 400;

impl Pictures {
    /// The picture, when it is there; asked for otherwise, once.
    pub fn get(&mut self, key: &str, want: impl FnOnce() -> Wanted) -> Option<Image> {
        if let Some((s, used)) = self.known.get_mut(key) {
            *used = self.frame;
            return if let State::Here(i) = s { Some(*i) } else { None };
        }
        self.known.insert(key.into(), (State::Coming, self.frame));
        if let Some(a) = &self.ask { let _ = a.send((key.into(), want())); }
        None
    }
    /// As `get`; while the picture is drawn, the one that was at this place before it, as an empty place would flicker at every value.
    pub fn at(&mut self, place: String, key: &str, want: impl FnOnce() -> Wanted) -> Option<Image> {
        let i = self.get(key, want);
        if !matches!(self.known.get(key), Some((State::Coming, _))) { self.last.insert(place, key.into()); return i; }
        let (s, used) = self.known.get_mut(self.last.get(&place)?)?;
        *used = self.frame;
        if let State::Here(i) = s { Some(*i) } else { None }
    }
    pub fn file(&mut self, p: &std::path::Path) -> Option<Image> { self.get(&format!("file {}", p.display()), || Wanted::File(p.into())) }

    /// Takes what was drawn since the last frame, and frees the oldest of too many.
    pub fn arrived(&mut self, all: &ialos::App) {
        self.frame += 1;
        while let Ok((k, i)) = self.came.try_recv() {
            let s = i.and_then(|i| all.image_rgba(&i, i.width(), i.height()).ok()).map_or(State::None, State::Here);
            if let Some((State::Here(i), _)) = self.known.insert(k, (s, self.frame)) { self.old.push((self.frame, i)); }
            super::wake();
        }
        let now = self.frame;
        self.old.retain(|(at, i)| { let keep = at + 2 > now; if !keep { all.free_image(*i); } keep });
        if self.known.len() > KEPT + 200 {
            let mut old: Vec<_> = self.known.iter().filter(|(_, (s, u))| !matches!(s, State::Coming) && u + 2 < self.frame).map(|(k, (_, u))| (*u, k.clone())).collect();
            old.sort();
            for (_, k) in old.into_iter().take(self.known.len() - KEPT) { if let Some((State::Here(i), _)) = self.known.remove(&k) { all.free_image(i); } }
        }
    }
    /// The files may be others now: they are read again.
    pub fn forget(&mut self) {
        self.last.clear();
        let now = self.frame;
        self.old.extend(self.known.drain().filter_map(|(_, (s, _))| if let State::Here(i) = s { Some((now, i)) } else { None }));
    }
    /// Whether this one is still read.
    pub fn coming(&self, p: &std::path::Path) -> bool { matches!(self.known.get(&format!("file {}", p.display())), Some((State::Coming, _))) }
}
