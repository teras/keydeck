// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2025 Panayotis Katsaloulis

use std::sync::LazyLock;
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Represents a Windows application with its name and icon path
#[derive(Debug, Clone, Serialize)]
pub struct AppInfo {
    pub name: String,
    pub icon_path: String, // Path to extracted .ico or .png file
}

/// Cache for application list to avoid repeated filesystem scanning
static APP_CACHE: LazyLock<Mutex<Option<Vec<AppInfo>>>> = LazyLock::new(|| Mutex::new(None));

/// Find all applications from Windows Start Menu shortcuts
pub fn find_applications() -> Result<Vec<AppInfo>, String> {
    // Check cache first
    {
        let cache = APP_CACHE.lock().unwrap();
        if let Some(apps) = cache.as_ref() {
            return Ok(apps.clone());
        }
    }

    let mut apps = Vec::new();
    let mut seen_names = HashMap::new();

    // Scan Start Menu locations
    let start_menu_paths = get_start_menu_paths()?;

    for base_path in start_menu_paths {
        if let Err(e) = scan_directory_for_shortcuts(&base_path, &mut apps, &mut seen_names) {
            eprintln!("Warning: Failed to scan {}: {}", base_path.display(), e);
        }
    }

    // Sort by name
    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

    // Cache the result
    {
        let mut cache = APP_CACHE.lock().unwrap();
        *cache = Some(apps.clone());
    }

    Ok(apps)
}

/// Get Start Menu paths for all users and current user
fn get_start_menu_paths() -> Result<Vec<PathBuf>, String> {
    let mut paths = Vec::new();

    // All Users Start Menu
    if let Ok(program_data) = std::env::var("ProgramData") {
        let all_users_menu = PathBuf::from(program_data)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs");
        if all_users_menu.exists() {
            paths.push(all_users_menu);
        }
    }

    // Current User Start Menu
    if let Ok(app_data) = std::env::var("APPDATA") {
        let user_menu = PathBuf::from(app_data)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs");
        if user_menu.exists() {
            paths.push(user_menu);
        }
    }

    if paths.is_empty() {
        return Err("Could not find Start Menu directories".to_string());
    }

    Ok(paths)
}

/// Recursively scan a directory for .lnk files
fn scan_directory_for_shortcuts(
    dir: &Path,
    apps: &mut Vec<AppInfo>,
    seen_names: &mut HashMap<String, usize>,
) -> Result<(), String> {
    let entries = fs::read_dir(dir)
        .map_err(|e| format!("Failed to read directory {}: {}", dir.display(), e))?;

    for entry in entries.flatten() {
        let path = entry.path();

        if path.is_dir() {
            // Recursively scan subdirectories
            let _ = scan_directory_for_shortcuts(&path, apps, seen_names);
        } else if path.extension().and_then(|s| s.to_str()) == Some("lnk") {
            if let Ok(app_info) = parse_shortcut(&path) {
                // Deduplicate by name
                let name_lower = app_info.name.to_lowercase();
                if !seen_names.contains_key(&name_lower) {
                    seen_names.insert(name_lower, apps.len());
                    apps.push(app_info);
                }
            }
        }
    }

    Ok(())
}

/// Parse a .lnk shortcut file and extract application info
fn parse_shortcut(lnk_path: &Path) -> Result<AppInfo, String> {
    // Parse the .lnk file using the lnk crate. `lnk::Error` does not implement
    // Display, so format it with `{:?}`.
    let shortcut =
        lnk::ShellLink::open(lnk_path).map_err(|e| format!("Failed to parse shortcut: {:?}", e))?;

    // Get the target path. The accessors return references to `Option`s
    // (`&Option<..>`), so clone the inner values out to own them.
    let target_path = shortcut
        .link_info()
        .as_ref()
        .and_then(|info| info.local_base_path().clone())
        .or_else(|| shortcut.relative_path().clone())
        .ok_or_else(|| "No target path found in shortcut".to_string())?;

    // Get the application name from the shortcut filename
    let app_name = lnk_path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "Invalid shortcut filename".to_string())?
        .to_string();

    // Get icon location (prefer explicit icon, fallback to target exe)
    let icon_path = shortcut
        .icon_location()
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| target_path.to_string());

    // Clean up icon path (remove icon index if present, e.g., "app.exe,0")
    let icon_path = icon_path
        .split(',')
        .next()
        .unwrap_or(&icon_path)
        .to_string();

    Ok(AppInfo {
        name: app_name,
        icon_path,
    })
}

/// Whether the picture is inside a program (.exe or .dll).
pub fn is_pe_file(path: &Path) -> bool {
    path.extension().and_then(|s| s.to_str()).is_some_and(|e| matches!(e.to_lowercase().as_str(), "exe" | "dll"))
}

/// The icon of a program's file.
pub fn icon_from_pe(path: &Path) -> Result<image::DynamicImage, String> {
    // none that is worth its reading is larger
    const MOST: u64 = 512 * 1024 * 1024;
    if fs::metadata(path).map_err(|e| e.to_string())?.len() > MOST {
        return Err("the program is too large".to_string());
    }
    let exe = fs::read(path).map_err(|e| e.to_string())?;
    // someone else's file, read by a library that may not expect what is in it
    let icons = std::panic::catch_unwind(|| exeico::get_icos(&exe).map_err(|e| e.to_string()))
        .map_err(|_| "the program's icons cannot be read".to_string())??;
    let first = icons.first().ok_or_else(|| "the program has no icon".to_string())?;
    crate::icons::decode(&first.data)
}
