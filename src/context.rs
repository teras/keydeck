// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025 Panayotis Katsaloulis

//! Shared store of external "context variables".
//!
//! An external process (e.g. a terminal watcher) pushes `key=value` pairs into the
//! running daemon via the control socket (`keydeck --set`). Pages match against them
//! through the unified `when` conditions, and buttons can display them via
//! `${var:name}`. The store is independent of the config file and survives reloads.

use indexmap::IndexMap;
use std::sync::{Arc, RwLock};

/// Thread-shared map of context variable name -> value.
pub type ContextVars = Arc<RwLock<IndexMap<String, String>>>;

/// Creates a new empty context-variable store.
pub fn new_context_vars() -> ContextVars {
    Arc::new(RwLock::new(IndexMap::new()))
}

/// Sets a variable, or clears it (`None`). Whether it was another one before.
pub fn set_var(vars: &ContextVars, key: String, value: Option<String>) -> bool {
    let mut vars = vars.write().unwrap();
    let changed = match value {
        Some(v) if vars.get(&key) == Some(&v) => false,
        Some(v) => {
            verbose_log!("Context variable {}={}", key, v);
            vars.insert(key, v);
            true
        }
        None => vars.shift_remove(&key).inspect(|_| verbose_log!("Context variable {} cleared", key)).is_some(),
    };
    drop(vars);
    #[cfg(unix)]
    if changed { crate::listener_context::value_changed(); }
    changed
}

/// A pull-style context source that the daemon must poke when a matching window
/// gains focus (e.g. an in-daemon D-Bus resolver). The core knows nothing about
/// what the source is — the `pattern` and the `on_focus` hook are supplied by the
/// integration that owns that knowledge. Push sources (external watchers that call
/// `keydeck --set` on their own) do not register here at all.
pub struct PullTrigger {
    /// Lowercase substring matched against the focused window class.
    pub pattern: String,
    /// Fired when a window whose class contains `pattern` gains focus; receives the
    /// focused window's title (caption). A source that manages several windows uses it
    /// to identify *which* one is focused, without racing the app's own lagging
    /// "active window" state.
    pub on_focus: Box<dyn Fn(&str) + Send>,
}

/// The values that a button may show.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Values {
    pub services: std::collections::BTreeMap<String, String>,
    pub variables: std::collections::BTreeMap<String, String>,
}
