// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025 Panayotis Katsaloulis

use serde::{Serialize, Deserialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub device_id: String,
    pub serial: String,
    pub manufacturer: String,
    pub model: String,
    pub firmware_version: String,
    pub button_layout: ButtonLayout,
    pub button_image: ButtonImage,
    #[serde(skip_serializing_if = "is_zero", default)]
    pub encoders: u8,
    #[serde(skip_serializing_if = "is_zero", default)]
    pub touchpoints: u8,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub lcd_strip: Option<LcdStrip>,
    pub is_visual: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ButtonLayout {
    pub rows: u8,
    pub columns: u8,
    pub total: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ButtonImage {
    pub width: usize,
    pub height: usize,
    pub format: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LcdStrip {
    pub width: usize,
    pub height: usize,
}

fn is_zero(num: &u8) -> bool {
    *num == 0
}
