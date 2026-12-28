// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025 Panayotis Katsaloulis

#[macro_export]
macro_rules! timestamp {
    () => {
        chrono::Local::now().format("%H:%M:%S%.3f")
    };
}

#[macro_export]
macro_rules! verbose_log {
    ($($arg:tt)*) => {
        if $crate::VERBOSITY.load(std::sync::atomic::Ordering::Relaxed) >= 2 {
            println!("[{}] {}", $crate::timestamp!(), format!($($arg)*));
        }
    };
}

#[macro_export]
macro_rules! detail_log {
    ($($arg:tt)*) => {
        if $crate::VERBOSITY.load(std::sync::atomic::Ordering::Relaxed) >= 1 {
            println!("[{}] {}", $crate::timestamp!(), format!($($arg)*));
        }
    };
}

#[macro_export]
macro_rules! error_log {
    ($($arg:tt)*) => {
        eprintln!("[{}] ERROR: {}", $crate::timestamp!(), format!($($arg)*))
    };
}

#[macro_export]
macro_rules! warn_log {
    ($($arg:tt)*) => {
        eprintln!("[{}] WARNING: {}", $crate::timestamp!(), format!($($arg)*))
    };
}

#[macro_export]
macro_rules! info_log {
    ($($arg:tt)*) => {
        println!("[{}] {}", $crate::timestamp!(), format!($($arg)*))
    };
}

/// Writes a file whole or not at all: beside it, down to the disk, then in its place. A link stays a link.
pub fn replace(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let tmp = real.with_extension("tmp");
    // who may read it stays as it was, from the first moment on
    let was = std::fs::metadata(&real).ok().map(|m| m.permissions());
    let _ = std::fs::remove_file(&tmp);
    let mut how = std::fs::File::options();
    how.write(true).create_new(true);
    #[cfg(unix)]
    if was.is_some() { std::os::unix::fs::OpenOptionsExt::mode(&mut how, 0o600); }
    let done = how.open(&tmp).and_then(|mut f| { if let Some(p) = was { f.set_permissions(p)?; } std::io::Write::write_all(&mut f, data)?; f.sync_all() }).and_then(|()| std::fs::rename(&tmp, &real));
    if done.is_err() { let _ = std::fs::remove_file(&tmp); }
    #[cfg(unix)]
    if let Some(d) = real.parent().filter(|_| done.is_ok()) { let _ = std::fs::File::open(d).and_then(|d| d.sync_all()); }
    done
}
