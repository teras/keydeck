// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025 Panayotis Katsaloulis

use std::fs::{self, File};
use std::io::{Read, Write};
use walkdir::WalkDir;
use zip::write::{SimpleFileOptions, ZipWriter};
use zip::CompressionMethod;

/// Creates a backup of the entire ~/.config/keydeck/ directory as a ZIP file.
///
/// # Behavior
/// - Includes: config.yaml, devices/ folder, symlinks (with absolute/relative paths preserved), and all other files
/// - Excludes: config.TIMESTAMP.yaml (timestamped backups), .service_prompt_count (internal state)
/// - Symlinks are stored as symlinks in the ZIP with proper Unix file type bits
///
/// # Errors
/// Returns an error if the configuration directory doesn't exist or if ZIP creation fails
pub fn backup_config_directory(zip_path: &str) -> Result<(), String> { backup_from(&crate::get_config_dir(), zip_path) }

pub fn backup_from(config_dir: &std::path::Path, zip_path: &str) -> Result<(), String> {

    // Check if config directory exists
    if !config_dir.exists() {
        return Err("Configuration directory does not exist yet. Nothing to backup.".to_string());
    }

    // Create zip file
    let file = File::create(zip_path).map_err(|e| format!("Failed to create zip file: {}", e))?;
    let mut zip = ZipWriter::new(file);

    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    // Walk through the config directory
    for entry in WalkDir::new(config_dir)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        let path = entry.path();
        let relative_path = path
            .strip_prefix(config_dir)
            .map_err(|e| format!("Failed to get relative path: {}", e))?;

        // Skip the root directory itself
        if relative_path.as_os_str().is_empty() {
            continue;
        }

        // Skip backup config files and internal state files
        if let Some(filename) = path.file_name() {
            let filename_str = filename.to_string_lossy();

            // Skip timestamped config backup files (config.TIMESTAMP.yaml)
            if crate::store::is_earlier(&filename_str) {
                continue;
            }

            // Skip internal state files
            if matches!(filename_str.as_ref(), ".service_prompt_count" | crate::store::DRAFT | ".keydeck.lock" | "keydeck.sock") {
                continue;
            }
        }

        let name = relative_path.to_string_lossy().to_string();

        // Check if it's a symlink
        let metadata =
            fs::symlink_metadata(path).map_err(|e| format!("Failed to read metadata: {}", e))?;

        if metadata.is_symlink() {
            // Store symlink as symlink in ZIP
            let target =
                fs::read_link(path).map_err(|e| format!("Failed to read symlink target: {}", e))?;

            // Convert target to string to preserve it exactly as-is
            let target_str = target
                .to_str()
                .ok_or_else(|| "Invalid symlink target path encoding".to_string())?;

            // Use add_symlink to manually write the symlink with exact target
            zip.add_symlink(&name, target_str, options)
                .map_err(|e| format!("Failed to add symlink to zip: {}", e))?;
        } else if path.is_file() {
            // Add file to zip
            zip.start_file(&name, options)
                .map_err(|e| format!("Failed to start file in zip: {}", e))?;

            let mut f = File::open(path).map_err(|e| format!("Failed to open file: {}", e))?;
            let mut buffer = Vec::new();
            f.read_to_end(&mut buffer)
                .map_err(|e| format!("Failed to read file: {}", e))?;

            zip.write_all(&buffer)
                .map_err(|e| format!("Failed to write file to zip: {}", e))?;
        } else if path.is_dir() {
            // Add directory to zip (with trailing slash)
            zip.add_directory(&name, options)
                .map_err(|e| format!("Failed to add directory to zip: {}", e))?;
        }
    }

    zip.finish()
        .map_err(|e| format!("Failed to finalize zip: {}", e))?;

    Ok(())
}

/// The most that a backup may unpack to: icons, not films.
const MOST_BYTES: u64 = 512 << 20;

/// Puts a backup in the place of what is in the configuration's folder.
///
/// It is unpacked beside the folder and looked at first: nothing changes unless all of it is good (no name that leads
/// out of the folder, a configuration that the server can run). What the backup has replaces what is there; what it
/// does not have stays. The configuration before it is kept as an earlier one.
pub fn restore_config_directory(zip_path: &str) -> Result<(), String> { restore_into(&crate::get_config_dir(), std::path::Path::new(zip_path)) }

pub fn restore_into(dir: &std::path::Path, from: &std::path::Path) -> Result<(), String> {
    let stage = dir.with_extension("restoring");
    let _ = fs::remove_dir_all(&stage);
    let done = unpack(&stage, from).and_then(|()| {
        let new = stage.join("config.yaml");
        if !new.exists() { return Err("This is not a backup of KeyDeck: it has no config.yaml".into()); }
        crate::store::read_at(&new).and_then(crate::pages::KeyDeckConfLoader::resolve)?;
        let fail = |e: std::io::Error| format!("Failed to put the backup in {}: {e}", dir.display());
        fs::create_dir_all(dir).map_err(fail)?;
        let old = dir.join("config.yaml");
        if old.exists() { fs::copy(&old, dir.join(chrono::Local::now().format("config.%Y%m%d_%H%M%S.yaml").to_string())).map_err(fail)?; }
        put(&stage, dir).map_err(fail)
    });
    let _ = fs::remove_dir_all(&stage);
    done
}

/// Moves what is in one folder into another, file by file; a folder that is there keeps the rest of what it has.
fn put(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    for e in fs::read_dir(from)? {
        let (src, dst) = { let e = e?; (e.path(), to.join(e.file_name())) };
        let (new, old) = (fs::symlink_metadata(&src)?, fs::symlink_metadata(&dst).ok());
        // a folder also when it is a link to one: what is in it goes there, as it was when it was saved
        if new.is_dir() && dst.is_dir() { put(&src, &dst)?; continue; }
        if old.is_some_and(|o| o.is_dir()) { return Err(std::io::Error::other(format!("{} is a folder", dst.display()))); }
        fs::rename(&src, &dst)?; // replaces a file or a link at once
    }
    Ok(())
}

fn unpack(stage: &std::path::Path, from: &std::path::Path) -> Result<(), String> {
    let file = File::open(from).map_err(|e| format!("Failed to open {}: {e}", from.display()))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("This is not a ZIP file: {e}"))?;
    fs::create_dir_all(stage).map_err(|e| format!("Failed to make {}: {e}", stage.display()))?;
    let mut left = MOST_BYTES;
    let mut links = vec![];
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|e| format!("The backup is damaged: {e}"))?;
        let name = f.enclosed_name().ok_or_else(|| format!("The backup has a name that leads out of its folder: {}", f.name()))?;
        let out = stage.join(&name);
        let fail = |e: std::io::Error| format!("Failed to unpack {}: {e}", name.display());
        if f.is_dir() { fs::create_dir_all(&out).map_err(fail)?; continue; }
        if let Some(p) = out.parent() { fs::create_dir_all(p).map_err(fail)?; }
        let mut data = vec![];
        (&mut f).take(left + 1).read_to_end(&mut data).map_err(fail)?;
        left = left.checked_sub(data.len() as u64).ok_or("The backup is too large")?;
        if f.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000) {
            links.push((out.clone(), String::from_utf8(data).map_err(|_| format!("The backup has a link that is not text: {}", name.display()))?));
        } else {
            fs::write(&out, &data).map_err(fail)?;
        }
    }
    // the links last, so that nothing is written through one
    for (out, target) in links {
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, &out).map_err(|e| format!("Failed to make the link {}: {e}", out.display()))?;
        #[cfg(not(unix))]
        warn_log!("The link {} -> {} is not restored on this system", out.display(), target);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder::folder;

    #[test]
    fn there_and_back() {
        let (a, b, out) = (folder("backup-a"), folder("backup-b"), folder("backup-zip"));
        let z = out.join("b.zip");
        fs::write(a.join("config.yaml"), "tick_time: 7.0\n").unwrap();
        fs::write(a.join("config.20260101_000000.yaml"), "old").unwrap();
        fs::create_dir(a.join("icons")).unwrap();
        fs::write(a.join("icons/x.png"), "x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("x.png", a.join("icons/link.png")).unwrap();
        backup_from(&a, z.to_str().unwrap()).unwrap();
        fs::write(b.join("config.yaml"), "tick_time: 3.0\n").unwrap();
        fs::create_dir(b.join("icons")).unwrap();
        fs::write(b.join("icons/mine.png"), "mine").unwrap();
        restore_into(&b, &z).unwrap();
        assert!(fs::read_to_string(b.join("config.yaml")).unwrap().contains("7.0"));
        assert!(b.join("icons/x.png").exists() && b.join("icons/mine.png").exists(), "what the backup does not have stays");
        #[cfg(unix)]
        assert_eq!(fs::read_link(b.join("icons/link.png")).unwrap(), std::path::PathBuf::from("x.png"));
        let earlier: Vec<_> = fs::read_dir(&b).unwrap().filter(|e| crate::store::is_earlier(e.as_ref().unwrap().file_name().to_str().unwrap())).collect();
        assert_eq!(earlier.len(), 1, "the one before it is kept, and the backup's own earlier ones are not in it");
    }

    #[test]
    fn a_bad_backup_changes_nothing() {
        let (b, z) = (folder("bad-b"), folder("bad-zip"));
        fs::write(b.join("config.yaml"), "tick_time: 3.0\n").unwrap();
        let make = |name: &str, files: &[(&str, &str)]| {
            let p = z.join(name);
            let mut w = ZipWriter::new(File::create(&p).unwrap());
            for (n, t) in files { w.start_file(*n, SimpleFileOptions::default()).unwrap(); w.write_all(t.as_bytes()).unwrap(); }
            w.finish().unwrap();
            p
        };
        for (p, why) in [
            (make("out.zip", &[("config.yaml", ""), ("../escaped", "x")]), "leads out"),
            (make("other.zip", &[("readme", "x")]), "no config.yaml"),
            (make("wrong.zip", &[("config.yaml", "tick_time: 100\n")]), "tick_time"),
        ] {
            assert!(restore_into(&b, &p).unwrap_err().contains(why), "{why}");
        }
        fs::write(z.join("no.zip"), "no").unwrap();
        assert!(restore_into(&b, &z.join("no.zip")).is_err());
        assert_eq!(fs::read_to_string(b.join("config.yaml")).unwrap(), "tick_time: 3.0\n");
        assert!(!b.parent().unwrap().join("escaped").exists() && !b.with_extension("restoring").exists());
    }
}
