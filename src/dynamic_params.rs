// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025 Panayotis Katsaloulis

use crate::context::ContextVars;
use crate::pages::ServiceConfig;
use crate::services::{ensure_service_started, get_service_value, ServicesState};
use crate::system_info::get_system_value;
use chrono::Local;
use indexmap::IndexMap;
use regex::Regex;
use std::collections::HashMap;
use std::env;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

/// Error indicator displayed when dynamic parameter evaluation fails
pub const ERROR_INDICATOR: &str = "⚠";

/// An icon's name with values in it (`cpu_${service:x}.png`) as a pattern of the names it may be; `None`: it has none.
pub fn varying(name: &str) -> Option<Regex> {
    let mut parts = name.split("${");
    let mut out = regex::escape(parts.next()?);
    for p in parts { out = out + ".*" + &regex::escape(p.split_once('}')?.1); }
    name.contains("${").then(|| Regex::new(&format!("^{out}$")).ok()).flatten()
}

/// Evaluates all dynamic parameters in a string and returns a map of parameter -> value.
/// Supports five provider types:
/// - ${time:FORMAT} - Current time using strftime format
/// - ${env:VAR} - Environment variable
/// - ${service:NAME} - Cached service value
/// - ${system:METRIC} - Built-in system metrics (CPU, RAM, temperatures)
/// - ${var:NAME} - External context variable (set via `keydeck --set`)
///
/// On error, returns ERROR_INDICATOR for that parameter.
pub fn evaluate_dynamic_params(
    text: &str,
    services_config: &Option<IndexMap<String, ServiceConfig>>,
    services_state: &ServicesState,
    services_active: &Arc<AtomicBool>,
    context_vars: &ContextVars,
) -> HashMap<String, String> {
    let mut params = HashMap::new();

    // Regex to match ${...} patterns
    let re = Regex::new(r"\$\{([^}]+)\}").unwrap();

    for cap in re.captures_iter(text) {
        let content = &cap[1]; // e.g., "time:%H:%M"

        // Parse provider type and argument
        let value = if let Some((provider, arg)) = content.split_once(':') {
            match provider {
                "time" => evaluate_time_provider(arg),
                "env" => evaluate_env_provider(arg),
                "service" => {
                    evaluate_service_provider(arg, services_config, services_state, services_active)
                }
                "system" => evaluate_system_provider(arg),
                "var" => evaluate_var_provider(arg, context_vars),
                _ => {
                    // Unknown provider
                    ERROR_INDICATOR.to_string()
                }
            }
        } else {
            // No colon, invalid format
            ERROR_INDICATOR.to_string()
        };

        // Store mapping from full pattern to value
        // Use content (not full_match) as key for substitution
        params.insert(content.to_string(), value);
    }

    params
}

/// Evaluates ${time:FORMAT} provider using chrono
fn evaluate_time_provider(format: &str) -> String {
    // `to_string` panics on a wrong format, `write!` says so
    let mut s = String::new();
    match std::fmt::Write::write_fmt(&mut s, format_args!("{}", Local::now().format(format))) {
        Ok(()) if !s.is_empty() => s,
        _ => ERROR_INDICATOR.to_string(),
    }
}

/// Evaluates ${env:VAR} provider
fn evaluate_env_provider(var_name: &str) -> String {
    env::var(var_name).unwrap_or_else(|_| ERROR_INDICATOR.to_string())
}

/// Evaluates ${var:NAME} provider — an external context variable set via `keydeck --set`.
/// Returns an empty string when the variable is unset (unlike other providers, an absent
/// context variable is normal, not an error).
fn evaluate_var_provider(name: &str, context_vars: &ContextVars) -> String {
    context_vars
        .read()
        .ok()
        .and_then(|vars| vars.get(name).cloned())
        .unwrap_or_default()
}

/// Evaluates ${service:NAME} provider
/// Lazily starts the service if not already running.
fn evaluate_service_provider(
    service_name: &str,
    services_config: &Option<IndexMap<String, ServiceConfig>>,
    services_state: &ServicesState,
    services_active: &Arc<AtomicBool>,
) -> String {
    // Check if services are configured
    let config_map = match services_config {
        Some(map) => map,
        None => return ERROR_INDICATOR.to_string(), // No services configured
    };

    // Ensure service is started (lazy spawn)
    if !ensure_service_started(service_name, config_map, services_state, services_active) {
        // Service not found in configuration
        return ERROR_INDICATOR.to_string();
    }

    // Get current value from cache
    get_service_value(service_name, services_state)
}

/// Evaluates ${system:METRIC} provider
fn evaluate_system_provider(metric: &str) -> String {
    match get_system_value(metric) {
        Ok(value) => value,
        Err(_) => ERROR_INDICATOR.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::new_services_state;

    #[test]
    fn test_time_provider() {
        let result = evaluate_time_provider("%Y");
        assert!(result.len() == 4); // Year is 4 digits
        assert!(result.parse::<i32>().is_ok());
    }

    #[test]
    fn a_wrong_time_format_is_an_error_not_a_panic() {
        assert_eq!(evaluate_time_provider("%Q"), ERROR_INDICATOR);
        assert_eq!(evaluate_time_provider("%"), ERROR_INDICATOR);
    }

    #[test]
    fn test_env_provider() {
        env::set_var("TEST_VAR", "test_value");
        let result = evaluate_env_provider("TEST_VAR");
        assert_eq!(result, "test_value");

        let result = evaluate_env_provider("NONEXISTENT_VAR_12345");
        assert_eq!(result, "⚠");
    }

    #[test]
    fn test_evaluate_dynamic_params() {
        env::set_var("USER_TEST", "testuser");

        let text = "Time: ${time:%H:%M} User: ${env:USER_TEST} Ctx: ${var:mode}";
        let services_state = new_services_state();
        let services_active = Arc::new(AtomicBool::new(true));
        let context_vars = crate::context::new_context_vars();
        context_vars
            .write()
            .unwrap()
            .insert("mode".to_string(), "focus".to_string());
        let params = evaluate_dynamic_params(
            text,
            &None,
            &services_state,
            &services_active,
            &context_vars,
        );

        assert!(params.contains_key("time:%H:%M"));
        assert!(params.contains_key("env:USER_TEST"));
        assert_eq!(params.get("env:USER_TEST").unwrap(), "testuser");
        assert_eq!(params.get("var:mode").unwrap(), "focus");
    }

    #[test]
    fn test_system_provider_invalid_metric() {
        let result = evaluate_system_provider("doesnotexist");
        assert_eq!(result, "⚠");
    }
}
