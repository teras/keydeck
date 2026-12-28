// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Panayotis Katsaloulis

//! A folder for a test, which goes with it, whether it passed or not.

use std::path::{Path, PathBuf};

pub struct Folder(PathBuf);
pub fn folder(name: &str) -> Folder {
    let d = std::env::temp_dir().join(format!("keydeck-test-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    Folder(d)
}
impl std::ops::Deref for Folder { type Target = Path; fn deref(&self) -> &Path { &self.0 } }
impl AsRef<Path> for Folder { fn as_ref(&self) -> &Path { &self.0 } }
impl Drop for Folder { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }
