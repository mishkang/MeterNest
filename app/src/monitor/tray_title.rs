use crate::prefs::{enabled_tray_source, normalize_enabled_providers};
use crate::util::locale_number;
use serde_json::Value;

pub(super) fn shows_values(preferences: &Value) -> bool {
    preferences["showTrayValue"] == true
}

fn selected_source(state: &Value, preferences: &Value) -> Option<String> {
    if !shows_values(preferences) {
        return None;
    }
    let enabled = normalize_enabled_providers(
        state.get("enabledProviders").or_else(|| preferences.get("enabledProviders")).cloned().unwrap_or_default()
    );
    Some(enabled_tray_source(preferences["trayValueSource"].as_str().unwrap_or("codex"), &enabled))
}

pub fn tray_value_title(state: &Value, preferences: &Value) -> String {
    let Some(source) = selected_source(state, preferences) else { return String::new() };
    if source == "workbuddy" {
        let workbuddy = state.get("workbuddy").cloned().unwrap_or(Value::Null);
        let balance = workbuddy.get("account").and_then(|account| account.get("balance")).and_then(Value::as_f64);
        let error = workbuddy.get("error").and_then(Value::as_str).unwrap_or("");
        return match balance {
            Some(value) if error.is_empty() && value.is_finite() => locale_number(value, 2, 0),
            _ => "—".to_string(),
        };
    }
    let account = state.get("account").cloned().unwrap_or(Value::Null);
    let bucket = account
        .get("buckets")
        .and_then(Value::as_array)
        .and_then(|buckets| {
            buckets
                .iter()
                .find(|bucket| bucket.get("id").and_then(Value::as_str) == Some("codex"))
                .or_else(|| buckets.first())
        });
    let remaining = bucket
        .and_then(|bucket| bucket.get("primary"))
        .and_then(|primary| primary.get("remainingPercent"))
        .and_then(Value::as_f64);
    let error = state.get("accountError").and_then(Value::as_str).unwrap_or("");
    match remaining {
        Some(value) if error.is_empty() && value.is_finite() => format!("{}%", value),
        _ => "—".to_string(),
    }
}

/// hover.js hoverSummary.
pub fn hover_summary(state: &Value, preferences: &Value, language: &str, total: impl Fn(&str) -> Option<String>) -> Value {
    use crate::i18n::text;
    let Some(source) = selected_source(state, preferences) else { return serde_json::json!({}) };
    let account = state.get("account").cloned().unwrap_or(Value::Null);
    let bucket = account
        .get("buckets")
        .and_then(Value::as_array)
        .and_then(|buckets| {
            buckets
                .iter()
                .find(|bucket| bucket.get("id").and_then(Value::as_str) == Some("codex"))
                .or_else(|| buckets.first())
        });
    let remaining = bucket
        .and_then(|bucket| bucket.get("primary"))
        .and_then(|primary| primary.get("remainingPercent"))
        .and_then(Value::as_f64);
    let account_error = state.get("accountError").and_then(Value::as_str).unwrap_or("");
    let account_loading = state.get("accountLoading").and_then(Value::as_bool).unwrap_or(false);
    let workbuddy = state.get("workbuddy").cloned().unwrap_or(Value::Null);
    let balance = workbuddy.get("account").and_then(|account| account.get("balance")).and_then(Value::as_f64);
    let workbuddy_error = workbuddy.get("error").and_then(Value::as_str).unwrap_or("");
    let workbuddy_loading = workbuddy.get("loading").and_then(Value::as_bool).unwrap_or(false);
    let mut summary = serde_json::Map::new();
    if source == "codex" {
        summary.insert(
            "codex".to_string(),
            Value::String(match remaining {
                Some(value) if value.is_finite() => {
                    let suffix = if !account_error.is_empty() || state["accountFromStartupCache"] == true { " · 上次结果" } else { "" };
                    format!("{value}%{}", text(language, suffix))
                }
                _ => {
                    if account_loading {
                        text(language, "正在查询…").to_string()
                    } else {
                        text(language, "暂不可读").to_string()
                    }
                }
            }),
        );
    }
    if source == "workbuddy" {
        summary.insert(
            "workbuddy".to_string(),
            Value::String(match balance {
                Some(value) if value.is_finite() => {
                    let suffix = if !workbuddy_error.is_empty() { " · 上次结果" } else { "" };
                    format!("{}{}", locale_number(value, 2, 2), text(language, suffix))
                }
                _ => {
                    if workbuddy_loading {
                        text(language, "正在查询…").to_string()
                    } else {
                        text(language, "暂不可读").to_string()
                    }
                }
            }),
        );
    }
    for (key, name, current, pool) in [
        ("codex", "Codex", "当前额度", "总额度"),
        ("workbuddy", "WorkBuddy", "当前积分", "总积分"),
    ] {
        if let Some(row) = summary.get_mut(key) {
            let amount = total(key).unwrap_or_else(|| "--".into());
            *row = Value::String(format!("{name} {} · {}\n{name} {} · {amount}",
                text(language, current), row.as_str().unwrap_or_default(), text(language, pool)));
        }
    }
    Value::Object(summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn icon_only_disables_values_and_hover_for_either_tray_source() {
        assert!(!shows_values(&json!({})));
        for source in ["codex", "workbuddy"] {
            let mut prefs = json!({"showTrayValue":false,"trayValueSource":source});
            assert!(!shows_values(&prefs));
            assert_eq!(tray_value_title(&json!({}), &prefs), "");
            assert_eq!(hover_summary(&json!({}), &prefs, "zh-Hans", |_| panic!()), json!({}));
            prefs["showTrayValue"] = json!(true);
            assert!(shows_values(&prefs));
        }
    }

    #[test]
    fn hover_only_reads_enabled_account_totals() {
        for (codex, workbuddy) in [(true,false), (false,true), (true,true)] {
            let state = json!({
                "enabledProviders":{"codex":codex,"workbuddy":workbuddy},
                "account":{"buckets":[{"primary":{"remainingPercent":89}}]},
                "workbuddy":{"account":{"balance":3662.92}}
            });
            for selected in ["codex", "workbuddy"] {
                let prefs = json!({"showTrayValue":true,"trayValueSource":selected});
                let expected = if !codex { "workbuddy" } else if !workbuddy { "codex" } else { selected };
                let rows = hover_summary(&state, &prefs, "zh-Hans", |key| {
                    assert_eq!(key, expected);
                    Some(if key == "codex" { "144%" } else { "7,512.00" }.into())
                });
                assert_eq!(rows.as_object().unwrap().len(), 1);
                if expected == "codex" {
                    assert_eq!(rows["codex"], "Codex 当前额度 · 89%\nCodex 总额度 · 144%");
                } else {
                    assert_eq!(rows["workbuddy"], "WorkBuddy 当前积分 · 3,662.92\nWorkBuddy 总积分 · 7,512.00");
                }
            }
        }
    }
}
