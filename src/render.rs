// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Panayotis Katsaloulis

//! How a button looks: the same picture for the device and for the window's grid.

use crate::graphics_renderer::{self, Area, BarDirection, BarStyle};
use crate::platform::process_escape_sequences;
use crate::press_effect::compose_button;
use crate::{Button, ColorMapEntry, Direction, DrawConfig, GraphicType, PressEffectConfig, TextConfig};
use image::imageops::{overlay, FilterType};
use image::{DynamicImage, Rgba, RgbaImage};
use indexmap::IndexMap;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub type Colors = Option<IndexMap<String, String>>;

/// A button with its `${...}` replaced by their values now.
#[derive(Clone, Debug)]
pub struct Visual {
    pub icon: Option<String>,
    pub background: Option<String>,
    pub draw: Vec<DrawConfig>,
    pub text: Option<String>,
    pub font_size: Option<f32>,
    pub outline: Option<String>,
    pub text_color: Option<String>,
}

fn put_values(text: &str, evaluate: &dyn Fn(&str) -> HashMap<String, String>) -> String {
    if !text.contains("${") { return text.to_string(); }
    evaluate(text).into_iter().fold(text.to_string(), |t, (k, v)| t.replace(&format!("${{{k}}}"), &v))
}

impl Visual {
    /// `evaluate` gives the value of each `${...}` of a text, by what is between the braces.
    pub fn new(b: &Button, evaluate: &dyn Fn(&str) -> HashMap<String, String>) -> Visual {
        let (text, font_size) = match &b.text {
            None => (None, None),
            Some(TextConfig::Simple(s)) => (Some(s), None),
            Some(TextConfig::Detailed { value, font_size }) => (Some(value), *font_size),
        };
        let some = |s: &Option<String>| s.clone().filter(|s| !s.is_empty());
        Visual {
            icon: some(&b.icon).map(|i| put_values(&i, evaluate)).filter(|i| !i.is_empty()),
            background: some(&b.background),
            draw: b.draw.iter().flatten().map(|d| DrawConfig { value: put_values(&d.value, evaluate), ..d.clone() }).collect(),
            text: text.filter(|t| !t.is_empty()).map(|t| process_escape_sequences(&put_values(t, evaluate)).into_iter().collect()),
            font_size,
            outline: some(&b.outline),
            text_color: some(&b.text_color),
        }
    }

    pub fn is_empty(&self) -> bool { self.icon.is_none() && self.background.is_none() && self.draw.is_empty() && self.text.is_none() }

    /// Equal for pictures that are equal, as long as the icon's file and the named colours stay.
    pub fn key(&self, effect: Option<&PressEffectConfig>) -> String { format!("{self:?}{effect:?}") }

    /// The picture without the press effect, as large as the effect leaves it.
    pub fn canvas(&self, (w, h): (u32, u32), effect: Option<&PressEffectConfig>, icon_dir: Option<&Path>, colors: &Colors) -> Result<RgbaImage, String> {
        let less = effect.map_or((0, 0), |e| bounded(e, (w, h)).canvas_reduction());
        let (w, h) = (w.saturating_sub(less.0).max(1), h.saturating_sub(less.1).max(1));
        let ground = match &self.background {
            Some(c) => { let (r, g, b) = color(c, colors).unwrap_or((0, 0, 0)); Rgba([r, g, b, 255]) }
            None => Rgba([0, 0, 0, 0]), // black on what has no transparency
        };
        let mut canvas = RgbaImage::from_pixel(w, h, ground);
        if let Some(icon) = &self.icon {
            let img = open(&find(icon, icon_dir).ok_or_else(|| format!("Image not found: {icon}"))?)?;
            let k = (w as f32 / img.width() as f32).min(h as f32 / img.height() as f32);
            let (iw, ih) = (((img.width() as f32 * k) as u32).clamp(1, w), ((img.height() as f32 * k) as u32).clamp(1, h));
            overlay(&mut canvas, &img.resize_exact(iw, ih, FilterType::Lanczos3), ((w - iw) / 2) as i64, ((h - ih) / 2) as i64);
        }
        for d in &self.draw { graphic(&mut canvas, d, colors); }
        if let Some(t) = &self.text {
            let rgb = |c: &Option<String>| c.as_ref().and_then(|c| color(c, colors).ok());
            let (fg, line) = (rgb(&self.text_color).map(|(r, g, b)| Rgba([r, g, b, 255])), rgb(&self.outline).map(|(r, g, b)| [r, g, b]));
            crate::text_renderer::render_text_on_canvas(&mut canvas, t, self.font_size, fg, line);
        }
        Ok(canvas)
    }
}

/// The effect with no more pixels than the button has room for.
fn bounded(e: &PressEffectConfig, (w, h): (u32, u32)) -> PressEffectConfig {
    let mut e = e.clone();
    let most = w.min(h) / 4;
    match &mut e {
        PressEffectConfig::Shrink { pixels, .. } | PressEffectConfig::Shift { pixels, .. } | PressEffectConfig::Emboss { pixels, .. } => *pixels = (*pixels).min(most),
    }
    e
}

/// The whole button, pressed or not.
pub fn with_effect(canvas: &RgbaImage, (w, h): (u32, u32), effect: &PressEffectConfig, pressed: bool, colors: &Colors) -> RgbaImage {
    let border = effect.border_color().and_then(|c| color(c, colors).ok()).map(|(r, g, b)| Rgba([r, g, b, 255]));
    compose_button(canvas, w, h, &bounded(effect, (w, h)), pressed, border)
}

fn graphic(canvas: &mut RgbaImage, d: &DrawConfig, colors: &Colors) {
    let pad = d.padding.unwrap_or(5);
    let (x, y) = d.position.map_or((pad as i64, pad as i64), |p| (p[0] as i64, p[1] as i64));
    let area = Area { x, y, width: d.width.unwrap_or(canvas.width().saturating_sub(2 * pad)), height: d.height.unwrap_or(canvas.height().saturating_sub(2 * pad)) };
    let range = (d.range[0], d.range[1]);
    let base = d.color.as_ref().map_or((255, 255, 255), |c| color(c, colors).unwrap_or((255, 255, 255)));
    let at = |v: f32| d.color_map.as_ref().and_then(|m| in_map(m, v, range, colors)).unwrap_or(base);
    let style = BarStyle {
        segments: d.segments,
        direction: match d.direction {
            Some(Direction::LeftToRight) => BarDirection::LeftToRight,
            Some(Direction::RightToLeft) => BarDirection::RightToLeft,
            Some(Direction::TopToBottom) => BarDirection::TopToBottom,
            Some(Direction::BottomToTop) | None => BarDirection::BottomToTop,
        },
    };
    let values: Vec<f32> = d.value.split_whitespace().filter_map(|s| s.parse().ok()).filter(|v: &f32| v.is_finite()).collect();
    let Some(&first) = values.first() else { return };
    match d.graphic_type {
        GraphicType::Bar => graphics_renderer::render_bar(canvas, area, first, range, at(first), style),
        GraphicType::Gauge => graphics_renderer::render_gauge(canvas, area, first, range, at(first)),
        GraphicType::MultiBar => {
            let colors: Vec<_> = values.iter().map(|&v| at(v)).collect();
            graphics_renderer::render_multi_bar(canvas, area, &values, range, &colors, d.bar_spacing.unwrap_or(2), style)
        }
    }
}

fn in_map(map: &[ColorMapEntry], v: f32, (lo, hi): (f32, f32), colors: &Colors) -> Option<(u8, u8, u8)> {
    let percent = if hi > lo { ((v - lo) / (hi - lo) * 100.0).clamp(0.0, 100.0) } else { 0.0 };
    let mut m: Vec<_> = map.iter().filter_map(|ColorMapEntry::Array([t, c])| Some((t.as_f64()? as f32, color(c.as_str()?, colors).ok()?))).collect();
    m.sort_by(|a, b| a.0.total_cmp(&b.0));
    (!m.is_empty()).then(|| graphics_renderer::calculate_color_from_map(percent, &m))
}

/// A colour: `0xRRGGBB`, `0xAARRGGBB` (over black), `#RRGGBB`, `RRGGBB`, or a name of the configuration.
pub fn color(c: &str, named: &Colors) -> Result<(u8, u8, u8), String> {
    let mut c = c.trim();
    for _ in 0..16 { // names may stand for names; not for ever
        if let Some(rgb) = hex(c) { return Ok(rgb); }
        c = named.as_ref().and_then(|n| n.get(c)).ok_or_else(|| format!("Not a colour: '{c}'"))?.trim();
    }
    Err(format!("The colour '{c}' goes round in circles"))
}

fn hex(c: &str) -> Option<(u8, u8, u8)> {
    let long = c.starts_with("0x");
    let h = c.strip_prefix("0x").or_else(|| c.strip_prefix('#')).unwrap_or(c);
    if !(h.len() == 6 || h.len() == 8 && long) || !h.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
    let v = u32::from_str_radix(h, 16).ok()?;
    let a = if h.len() == 8 { (v >> 24) as f32 / 255.0 } else { 1.0 };
    let at = |s: u32| ((v >> s & 255) as f32 * a).round() as u8;
    Some((at(16), at(8), at(0)))
}

/// An icon's file: a path, or a name in the icons' folder.
pub fn find(icon: &str, dir: Option<&Path>) -> Option<PathBuf> {
    [Some(PathBuf::from(icon)), dir.map(|d| d.join(icon.replace('\\', "/")))].into_iter().flatten().find(|p| p.is_file())
}

pub fn open(path: &Path) -> Result<DynamicImage, String> { image::open(path).map_err(|e| format!("Error while opening image {}: {e}", path.display())) }

#[cfg(test)]
mod tests {
    use super::*;

    fn button(yaml: &str) -> Button { serde_yaml_ng::from_str(yaml).unwrap() }
    fn none(_: &str) -> HashMap<String, String> { HashMap::new() }

    #[test]
    fn colours() {
        let named: Colors = Some([("bg", "0x102030"), ("a", "b"), ("b", "a"), ("x", "bg")].map(|(k, v)| (k.into(), v.into())).into());
        assert_eq!(color("0xFF8000", &None), Ok((255, 128, 0)));
        assert_eq!(color("#ff8000", &None), Ok((255, 128, 0)));
        assert_eq!(color("0x80FFFFFF", &None), Ok((128, 128, 128)));
        assert_eq!(color("x", &named), Ok((16, 32, 48)));
        assert!(color("a", &named).is_err(), "names that name each other end");
        assert!(color("0x\u{e9}\u{e9}\u{e9}", &None).is_err(), "what is not ASCII is no colour, and no panic");
        assert!(color("", &None).is_err());
    }

    #[test]
    fn a_button_is_drawn() {
        let v = Visual::new(&button("background: '0x204060'\ntext: ok\ndraw: [{type: bar, value: '50', range: [0, 100], color: '#00ff00', padding: 0, width: 10}]"), &none);
        let c = v.canvas((72, 72), None, None, &None).unwrap();
        assert_eq!(c.get_pixel(71, 0).0, [0x20, 0x40, 0x60, 255]);
        assert_eq!(c.get_pixel(2, 70).0[..3], [0, 255, 0], "the bar is half full from the bottom");
        assert_eq!(c.get_pixel(2, 5).0[..3], [0x20, 0x40, 0x60]);
        assert!(c.pixels().any(|p| p.0[0] > 200 && p.0[2] > 200), "the text is white");
    }

    #[test]
    fn values_and_escapes() {
        let v = Visual::new(&button("text: 'a\\n${env:X}'"), &|_| [("env:X".to_string(), "7".to_string())].into());
        assert_eq!(v.text.as_deref(), Some("a\n7"));
        assert!(Visual::new(&button("text: ''"), &none).is_empty());
    }

    #[test]
    fn an_effect_larger_than_the_button() {
        let v = Visual::new(&button("background: '0xffffff'"), &none);
        for kind in ["shrink", "shift", "emboss"] {
            let e: PressEffectConfig = serde_yaml_ng::from_str(&format!("{{type: {kind}, pixels: 4000000000}}")).unwrap();
            let c = v.canvas((72, 72), Some(&e), None, &None).unwrap();
            for pressed in [false, true] { assert_eq!(with_effect(&c, (72, 72), &e, pressed, &None).dimensions(), (72, 72)); }
        }
    }
}
