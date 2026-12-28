// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2025 Panayotis Katsaloulis

use image::GenericImageView;
use std::sync::LazyLock;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppInfo {
    pub name: String,
    pub icon_path: String,
}

// Cache for application list
static APP_CACHE: LazyLock<Mutex<Option<Vec<AppInfo>>>> = LazyLock::new(|| Mutex::new(None));

/// Main public function to find all applications
pub fn find_applications() -> Result<Vec<AppInfo>, String> {
    // Check cache first
    {
        let cache = APP_CACHE.lock().unwrap();
        if let Some(cached_apps) = cache.as_ref() {
            return Ok(cached_apps.clone());
        }
    }

    // Scan desktop files
    let apps = scan_desktop_files()?;

    // Cache the results
    {
        let mut cache = APP_CACHE.lock().unwrap();
        *cache = Some(apps.clone());
    }

    Ok(apps)
}

/// Scan .desktop file directories and parse them
/// Where programs' data are, the user's first (XDG's base directories), with Flatpak's and Snap's, which a service is not always told of.
fn data_dirs() -> Vec<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let set = |n: &str| std::env::var(n).ok().filter(|v| !v.is_empty());
    let mut v = vec![set("XDG_DATA_HOME").map_or_else(|| home.join(".local/share"), PathBuf::from), home.join(".local/share/flatpak/exports/share")];
    v.extend(set("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into()).split(':').filter(|d| d.starts_with('/')).map(PathBuf::from));
    v.extend(["/usr/share", "/var/lib/flatpak/exports/share", "/var/lib/snapd/desktop"].map(PathBuf::from));
    let mut seen = std::collections::HashSet::new();
    v.retain(|d| seen.insert(d.clone()));
    v
}

fn scan_desktop_files() -> Result<Vec<AppInfo>, String> {
    // Desktop file locations
    let desktop_dirs: Vec<PathBuf> = data_dirs().iter().map(|d| d.join("applications")).collect();

    // Collect all .desktop files first
    let mut desktop_files = Vec::new();
    let mut names = std::collections::HashSet::new();
    for dir in desktop_dirs {
        if !dir.exists() {
            continue;
        }

        let entries = fs::read_dir(&dir)
            .map_err(|e| format!("Failed to read directory {}: {}", dir.display(), e))?;

        for entry in entries.flatten() {
            let path = entry.path();
            // the first of a name stands for the ones after it
            if path.extension().and_then(|s| s.to_str()) == Some("desktop") && names.insert(entry.file_name()) {
                desktop_files.push(path);
            }
        }
    }

    // Parse desktop files in parallel (this is where icon conversion happens)
    let apps: Vec<AppInfo> = desktop_files
        .par_iter()
        .filter_map(|path| parse_desktop_file(path))
        .map(|(name, icon_path)| AppInfo {
            name,
            icon_path,
        })
        .collect();

    // Sort by name
    let mut apps = apps;
    apps.sort_by_key(|a| a.name.to_lowercase());

    Ok(apps)
}

/// Parse a .desktop file and extract name and icon path
fn parse_desktop_file(path: &Path) -> Option<(String, String)> {
    let content = fs::read_to_string(path).ok()?;

    let mut in_desktop_entry = false;
    let mut app_type = None;
    let mut name = None;
    let mut icon = None;
    let mut no_display = false;
    let mut hidden = false;

    for line in content.lines() {
        let line = line.trim();

        // Check section headers
        if line.starts_with('[') && line.ends_with(']') {
            in_desktop_entry = line == "[Desktop Entry]";
            continue;
        }

        if !in_desktop_entry {
            continue;
        }

        // Parse key=value pairs
        if let Some((key, value)) = line.split_once('=') {
            match key.trim() {
                "Type" => app_type = Some(value.trim().to_string()),
                "Name" => name = Some(value.trim().to_string()),
                "Icon" => icon = Some(value.trim().to_string()),
                "NoDisplay" => no_display = value.trim() == "true",
                "Hidden" => hidden = value.trim() == "true",
                _ => {}
            }
        }
    }

    // Only process applications
    if app_type.as_deref() != Some("Application") {
        return None;
    }

    // Skip hidden or NoDisplay entries
    if no_display || hidden {
        return None;
    }

    let name = name?;
    let icon_field = icon?;

    // Resolve icon path
    let icon_path = resolve_icon_path(&icon_field)?;

    Some((name, icon_path))
}

/// Get or create cache directory for normalized icons
fn get_cache_icons_dir() -> Result<PathBuf, String> {
    let home =
        std::env::var("HOME").map_err(|_| "HOME environment variable not set".to_string())?;
    let cache_dir = PathBuf::from(home).join(".cache/keydeck/icons");

    if !cache_dir.exists() {
        fs::create_dir_all(&cache_dir)
            .map_err(|e| format!("Failed to create cache icons directory: {}", e))?;
    }

    Ok(cache_dir)
}

/// Cache and normalize icon to 256x256 PNG with timestamp-based invalidation
/// Processes ALL image formats, scales to max 256x256, and caches to ~/.cache/keydeck/icons/
fn cache_and_normalize_icon(source_path: &Path) -> Result<PathBuf, String> {
    // Create cache directory
    let cache_dir = get_cache_icons_dir()?;

    // Convert source path to safe filename: /usr/share/icons/audacity.xpm -> _usr_share_icons_audacity.xpm.png
    let safe_name = source_path
        .to_string_lossy()
        .replace(['/', '\\'], "_");
    let cache_path = cache_dir.join(format!("{}.png", safe_name));

    // Check if cache is valid (exists and is newer than source)
    if cache_path.exists() {
        if let (Ok(source_meta), Ok(cache_meta)) =
            (fs::metadata(source_path), fs::metadata(&cache_path))
        {
            if let (Ok(source_mtime), Ok(cache_mtime)) =
                (source_meta.modified(), cache_meta.modified())
            {
                if cache_mtime >= source_mtime {
                    // Cache is valid, return cached path
                    return Ok(cache_path);
                }
            }
        }
    }

    // Cache miss or invalid - need to regenerate
    let ext = source_path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_lowercase());

    // Load and normalize based on format
    match ext.as_deref() {
        Some("svg") => normalize_svg_to_cache(source_path, &cache_path),
        Some("png") | Some("jpg") | Some("jpeg") | Some("gif") | Some("bmp") | Some("webp") => {
            normalize_raster_to_cache(source_path, &cache_path)
        }
        Some("xpm") => normalize_xpm_to_cache(source_path, &cache_path),
        _ => Err(format!("Unsupported format: {:?}", ext)),
    }
}

/// Normalize SVG to 256x256 PNG
fn normalize_svg_to_cache(source_path: &Path, cache_path: &Path) -> Result<PathBuf, String> {
    use resvg::usvg;

    // Read SVG file
    let svg_data = fs::read(source_path).map_err(|e| format!("Failed to read SVG: {}", e))?;

    // Parse SVG
    let options = usvg::Options::default();
    let tree = usvg::Tree::from_data(&svg_data, &options)
        .map_err(|e| format!("Failed to parse SVG: {}", e))?;

    // Calculate size (limit to 256x256, maintain aspect ratio)
    let size = tree.size();
    let scale = (256.0 / size.width().max(size.height())).min(1.0);
    let width = (size.width() * scale) as u32;
    let height = (size.height() * scale) as u32;

    // Render to pixmap
    let mut pixmap =
        resvg::tiny_skia::Pixmap::new(width, height).ok_or("Failed to create pixmap")?;

    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );

    // Save as PNG
    pixmap
        .save_png(cache_path)
        .map_err(|e| format!("Failed to save PNG: {}", e))?;

    Ok(cache_path.to_path_buf())
}

/// Normalize raster images (PNG/JPG/GIF/BMP/WebP) to 256x256 PNG
fn normalize_raster_to_cache(source_path: &Path, cache_path: &Path) -> Result<PathBuf, String> {
    // Load image with the image crate
    let img = image::open(source_path).map_err(|e| format!("Failed to load image: {}", e))?;

    // Get current dimensions
    let (width, height) = img.dimensions();

    // Scale down if larger than 256x256 (maintain aspect ratio)
    let scaled_img = if width > 256 || height > 256 {
        let scale = 256.0 / width.max(height) as f32;
        let new_width = (width as f32 * scale) as u32;
        let new_height = (height as f32 * scale) as u32;
        img.resize_exact(new_width, new_height, image::imageops::FilterType::Lanczos3)
    } else {
        img
    };

    // Convert to RGBA and save as PNG
    let rgba = scaled_img.to_rgba8();
    rgba.save(cache_path)
        .map_err(|e| format!("Failed to save PNG: {}", e))?;

    Ok(cache_path.to_path_buf())
}

/// Check if ImageMagick convert command is available
fn is_imagemagick_available() -> bool {
    Command::new("convert")
        .arg("-version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

/// Normalize XPM to 256x256 PNG using ImageMagick
fn normalize_xpm_to_cache(source_path: &Path, cache_path: &Path) -> Result<PathBuf, String> {
    // Check if convert is available first
    if !is_imagemagick_available() {
        return Err(
            "ImageMagick 'convert' command not found. Please install ImageMagick to use XPM icons."
                .to_string(),
        );
    }

    // Use ImageMagick to convert and resize in one step
    let status = Command::new("convert")
        .arg(source_path)
        .arg("-resize")
        .arg("256x256>") // Only shrink if larger, maintain aspect ratio
        .arg(cache_path)
        .status();

    match status {
        Ok(status) if status.success() => Ok(cache_path.to_path_buf()),
        Ok(_) => Err("ImageMagick conversion failed".to_string()),
        Err(e) => Err(format!("Failed to run convert command: {}", e)),
    }
}

/// Resolve icon name/path to actual file path, converting XPM/SVG to PNG if needed
fn resolve_icon_path(icon_field: &str) -> Option<String> {
    // If it's already an absolute path, use it directly
    if icon_field.starts_with('/') {
        let path = PathBuf::from(icon_field);
        if path.exists() {
            return convert_if_needed(&path);
        }
        return None;
    }

    // It's an icon name, search common locations
    let icon_name = icon_field;
    let extensions = ["png", "svg", "xpm", "jpg"];

    // 1. Check the pixmaps
    let data = data_dirs();
    for dir in &data {
        for ext in &extensions {
            let pixmap_path = dir.join("pixmaps").join(format!("{}.{}", icon_name, ext));
            if pixmap_path.exists() {
                return convert_if_needed(&pixmap_path);
            }
        }
    }

    // 2. Check hicolor theme (common sizes)
    let sizes = ["48x48", "64x64", "128x128", "256x256", "scalable"];
    let icon_theme_dirs = data.iter().map(|d| d.join("icons/hicolor"));

    for theme_dir in icon_theme_dirs {
        for size in &sizes {
            for ext in &extensions {
                let icon_path = theme_dir
                    .join(size)
                    .join("apps")
                    .join(format!("{}.{}", icon_name, ext));
                if icon_path.exists() {
                    return convert_if_needed(&icon_path);
                }
            }
        }
    }

    None
}

/// Cache and normalize all icons to 256x256 PNG
fn convert_if_needed(path: &Path) -> Option<String> {
    // Always cache and normalize ALL formats (including PNG/JPG)
    // This ensures consistent size and location
    match cache_and_normalize_icon(path) {
        Ok(cached_path) => Some(cached_path.to_string_lossy().to_string()),
        Err(_) => {
            // Caching/normalization failed - skip this icon
            None
        }
    }
}
