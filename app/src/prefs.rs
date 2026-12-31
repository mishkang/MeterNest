use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

// provider-settings.js
pub fn default_enabled_providers() -> Value {
    json!({ "codex": true, "workbuddy": true })
}

pub fn normalize_enabled_providers(value: Value) -> Value {
    validate_enabled_providers(value).unwrap_or_else(|_| default_enabled_providers())
}

pub fn validate_enabled_providers(value: Value) -> Result<Value, String> {
    let enabled = |key| value.get(key).and_then(Value::as_bool).ok_or_else(|| "显示来源设置无效".to_string());
    let codex = enabled("codex")?;
    let workbuddy = enabled("workbuddy")?;
    if !(codex || workbuddy) {
        return Ok(json!({"codex":true,"workbuddy":false}));
    }
    Ok(json!({"codex":codex,"workbuddy":workbuddy}))
}

pub fn enabled_tray_source(source: &str, enabled: &Value) -> String {
    if (source == "codex" || source == "workbuddy") && enabled.get(source).and_then(Value::as_bool).unwrap_or(false) {
        source.to_string()
    } else if enabled.get("codex").and_then(Value::as_bool).unwrap_or(false) {
        "codex".to_string()
    } else {
        "workbuddy".to_string()
    }
}

// refresh-intervals.js
pub const DEFAULT_REFRESH_MINUTES: [(&str, i64); 6] =
    [("codex", 1), ("workbuddy", 3), ("feed", 10), ("models", 10),
     ("codexList", 5), ("workbuddyList", 5)];

fn is_minutes(value: &Value) -> bool {
    match value {
        Value::Number(number) => {
            if let Some(int) = number.as_i64() {
                int >= 1
            } else {
                false
            }
        }
        _ => false,
    }
}

pub fn normalize_refresh_minutes(value: Value) -> Value {
    let mut result = Map::new();
    for (key, fallback) in DEFAULT_REFRESH_MINUTES {
        let minutes = value.get(key).filter(|item| is_minutes(item)).and_then(Value::as_i64).unwrap_or(fallback);
        result.insert(key.to_string(), json!(minutes));
    }
    Value::Object(result)
}

pub fn validate_refresh_minutes(value: Value) -> Result<Value, String> {
    if !value.is_object() {
        return Err("刷新间隔必须是不小于 1 的正整数（分钟）".to_string());
    }
    for (key, _) in DEFAULT_REFRESH_MINUTES {
        if matches!(key, "models" | "codexList" | "workbuddyList") && value.get(key).is_none() {
            continue;
        }
        let item = value.get(key).cloned().unwrap_or(Value::Null);
        if !is_minutes(&item) {
            return Err("刷新间隔必须是不小于 1 的正整数（分钟）".to_string());
        }
    }
    Ok(normalize_refresh_minutes(value))
}

// automations/preferences.js
pub fn default_automation() -> Value {
    json!({
        "codex": { "onReset": false, "daily": false, "wake": false, "times": ["06:00", "11:02", "16:05"] },
        "workbuddy": { "daily": false }
    })
}

fn clock(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 5 || bytes[2] != b':' {
        return false;
    }
    let valid = |slice: &[u8], max: u8| {
        slice.iter().all(|b| b.is_ascii_digit()) && slice.iter().fold(0u32, |acc, b| acc * 10 + (b - b'0') as u32) < max as u32
    };
    valid(&bytes[0..2], 24) && valid(&bytes[3..5], 60)
}

pub fn normalize_automation(value: Value) -> Value {
    let codex = value.get("codex").cloned().unwrap_or(Value::Null);
    let times: Vec<String> = codex
        .get("times")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    let times = if times.len() <= 12 && times.iter().all(|time| clock(time)) {
        let mut unique: Vec<String> = BTreeMap::from_iter(times.iter().cloned().map(|t| (t, ()) ))
            .into_keys()
            .collect();
        unique.sort();
        unique
    } else {
        ["06:00", "11:02", "16:05"].iter().map(|s| s.to_string()).collect()
    };
    json!({
        "codex": {
            "wake": codex.get("wake").and_then(Value::as_bool).unwrap_or(false),
            "notify": codex.get("notify").and_then(Value::as_bool).unwrap_or(false),
            "onReset": codex.get("onReset").and_then(Value::as_bool).unwrap_or(false),
            "daily": codex.get("daily").and_then(Value::as_bool).unwrap_or(false) && !times.is_empty(),
            "times": times
        },
        "workbuddy": { "daily": value.get("workbuddy").and_then(|v| v.get("daily")).and_then(Value::as_bool).unwrap_or(false), "notify": value.get("workbuddy").and_then(|v| v.get("notify")).and_then(Value::as_bool).unwrap_or(false) }
    })
}

pub fn validate_automation(value: Value) -> Result<Value, String> {
    let invalid = "自动任务设置无效：时间须为不重复的 HH:mm，每日定时至少保留一个时间，最多 12 个。".to_string();
    let codex = value.get("codex").cloned().unwrap_or(Value::Null);
    let workbuddy = value.get("workbuddy").cloned().unwrap_or(Value::Null);
    if codex.is_null() || workbuddy.is_null() {
        return Err(invalid);
    }
    if let Some(wake) = codex.get("wake") {
        if !wake.is_boolean() {
            return Err(invalid);
        }
    }
    for field in ["onReset", "daily"] {
        match codex.get(field) {
            Some(item) if item.is_boolean() => {}
            _ => return Err(invalid),
        }
    }
    match workbuddy.get("daily") {
        Some(item) if item.is_boolean() => {}
        _ => return Err(invalid),
    }
    let times = match codex.get("times").and_then(Value::as_array) {
        Some(times) => times.clone(),
        None => return Err(invalid),
    };
    if times.len() > 12 {
        return Err(invalid);
    }
    let mut seen = std::collections::HashSet::new();
    for time in &times {
        match time.as_str() {
            Some(text) if clock(text) => {
                if !seen.insert(text.to_string()) {
                    return Err(invalid);
                }
            }
            _ => return Err(invalid),
        }
    }
    if codex.get("daily").and_then(Value::as_bool).unwrap_or(false) && times.is_empty() {
        return Err(invalid);
    }
    Ok(normalize_automation(value))
}

fn valid_theme(theme: &str) -> bool {
    matches!(theme, "pine" | "celadon" | "aurora" | "fjord" | "mist" | "carbon" | "almond" | "iris" | "claret" | "yuzu")
}
pub fn defaults() -> Value {
    let default_network_mode = "proxy";
    json!({
        "language": "system",
        "theme": "pine",
        "showResetFeed": true,
        "showWorkBuddyHistory": true,
        "openAtLogin": false,
        "keepDisplayOnLock": false,
        "networkMode": default_network_mode,
        "proxyUrl": "http://127.0.0.1:7897",
        "showTrayValue": false,
        "trayValueSource": "codex",
        "refreshMinutes": normalize_refresh_minutes(Value::Null),
        "enabledProviders": default_enabled_providers(),
        "automation": default_automation()
    })
}

fn validate_proxy_url(raw: &str) -> Result<String, String> {
    let proxy_url = raw.trim();
    if proxy_url.len() > 2048 {
        return Err("代理地址过长".to_string());
    }
    let parsed = url::Url::parse(proxy_url)
        .map_err(|_| "请输入完整代理地址，例如 http://127.0.0.1:7897".to_string())?;
    let scheme = parsed.scheme();
    let allowed = matches!(scheme, "http" | "https" | "socks5" | "socks4");
    let host_empty = parsed.host_str().is_none() || parsed.host_str() == Some("");
    let has_credentials = parsed.username() != "" || parsed.password().is_some();
    if !allowed
        || host_empty
        || has_credentials
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || !matches!(parsed.path(), "" | "/")
    {
        return Err("代理需使用 HTTP、HTTPS、SOCKS4 或 SOCKS5 地址，不含账号、路径或查询参数".to_string());
    }
    Ok(proxy_url.to_string())
}

/// Merge one committed setting into the latest persisted preferences.
pub fn patch_settings(previous: &Value, patch: &Value) -> Result<Value, String> {
    let invalid = || "设置格式无效".to_owned();
    let fields = patch.as_object().ok_or_else(invalid)?;
    let mut next = previous.clone();
    for (field, value) in fields {
        match field.as_str() {
            "refreshMinutes" => {
                for (provider, minutes) in value.as_object().ok_or_else(invalid)? {
                    if !DEFAULT_REFRESH_MINUTES.iter().any(|(name, _)| name == provider) {
                        return Err(invalid());
                    }
                    next["refreshMinutes"][provider] = minutes.clone();
                }
            }
            "workbuddy" => {
                for (key, setting) in value.as_object().ok_or_else(invalid)? {
                    if !matches!(key.as_str(), "notify" | "daily") || !setting.is_boolean() {
                        return Err(invalid());
                    }
                    next["automation"]["workbuddy"][key] = setting.clone();
                }
            }
            "enabledProviders" => {
                if value["codex"] == false && value["workbuddy"] == false {
                    return Err("至少保留一个显示来源".into());
                }
                next[field] = value.clone();
            }
            "language" | "theme" | "showResetFeed" | "showWorkBuddyHistory" | "openAtLogin"
            | "keepDisplayOnLock" | "networkMode" | "proxyUrl" | "showTrayValue" | "trayValueSource" => {
                next[field] = value.clone();
            }
            _ => return Err(invalid()),
        }
    }
    validate_settings(&next)
}

pub fn validate_settings(value: &Value) -> Result<Value, String> {
    if !value.is_object() {
        return Err("设置格式无效".to_string());
    }
    let open_at_login = value.get("openAtLogin").and_then(Value::as_bool);
    let network_mode = value.get("networkMode").and_then(Value::as_str);
    let proxy_raw = value.get("proxyUrl").and_then(Value::as_str);
    match (open_at_login, network_mode, proxy_raw) {
        (Some(login), Some(mode), Some(proxy)) => {
            if mode != "proxy" && mode != "direct" {
                return Err("设置格式无效".to_string());
            }
            if value.get("keepDisplayOnLock").is_some_and(|v| !v.is_boolean()) {
                return Err("设置格式无效".into());
            }
            let show_tray_value = value.get("showTrayValue").and_then(Value::as_bool).unwrap_or(false);
            let tray_value_source = value
                .get("trayValueSource")
                .and_then(Value::as_str)
                .filter(|item| *item == "codex" || *item == "workbuddy")
                .unwrap_or("codex")
                .to_string();
            let show_reset_feed = value.get("showResetFeed").and_then(Value::as_bool).unwrap_or(true);
            let show_workbuddy_history = value.get("showWorkBuddyHistory").and_then(Value::as_bool).unwrap_or(true);
            if !show_tray_value_valid(value) || tray_value_source.is_empty() {
                return Err("菜单栏显示设置无效".to_string());
            }
            if value.get("showResetFeed").is_some_and(|item| !item.is_boolean()) {
                return Err("额度动态显示设置无效".to_string());
            }
            if value.get("showWorkBuddyHistory").map(|item| !item.is_boolean()).unwrap_or(false) {
                return Err("积分与模型显示设置无效".to_string());
            }
            let enabled_providers = validate_enabled_providers(value.get("enabledProviders").cloned().unwrap_or(default_enabled_providers()))?;
            let refresh_minutes = validate_refresh_minutes(value.get("refreshMinutes").cloned().unwrap_or(Value::Null))?;
            let proxy_url = if mode == "proxy" || !proxy.trim().is_empty() {
                validate_proxy_url(proxy)?
            } else {
                proxy.trim().to_string()
            };
            let automation = validate_automation(value.get("automation").cloned().unwrap_or(default_automation()))?;
            let tray_source = enabled_tray_source(&tray_value_source, &enabled_providers);
            let language = match value.get("language") {
                None => "system",
                Some(value) => value.as_str().filter(|language| crate::i18n::valid_preference(language))
                    .ok_or_else(|| "界面语言无效".to_string())?,
            };
            let theme = match value.get("theme") {
                None => "pine",
                Some(value) => value.as_str().filter(|theme| valid_theme(theme))
                    .ok_or_else(|| "界面主题无效".to_string())?,
            };
            Ok(json!({
                "theme": theme,
                "language": language,
                "showResetFeed": show_reset_feed,
                "showWorkBuddyHistory": show_workbuddy_history,
                "openAtLogin": login,
                "keepDisplayOnLock": value["keepDisplayOnLock"] == true,
                "networkMode": mode,
                "proxyUrl": proxy_url,
                "showTrayValue": show_tray_value,
                "trayValueSource": tray_source,
                "refreshMinutes": refresh_minutes,
                "enabledProviders": enabled_providers,
                "automation": automation
            }))
        }
        _ => Err("设置格式无效".to_string()),
    }
}

fn show_tray_value_valid(value: &Value) -> bool {
    match value.get("showTrayValue") {
        Some(item) => item.is_boolean(),
        None => true,
    }
}

/// settings.js read(): defaults merged with saved values and normalization.
pub fn read_preferences(saved: &Value) -> Value {
    let mut merged = defaults();
    if let Some(object) = saved.as_object() {
        for (key, value) in object {
            match key.as_str() {
                "showResetFeed" | "showWorkBuddyHistory" => {
                    merged[key] = json!(value.as_bool() != Some(false));
                }
                "openAtLogin" | "showTrayValue" | "keepDisplayOnLock" => {
                    if let Some(flag) = value.as_bool() {
                        merged[key] = json!(flag);
                    }
                }
                "theme" => {
                    if value.as_str().is_some_and(valid_theme) {
                        merged[key] = value.clone();
                    }
                }
                "language" => {
                    if value.as_str().is_some_and(crate::i18n::valid_preference) {
                        merged[key] = value.clone();
                    }
                }
                "networkMode" => {
                    if let Some(mode) = value.as_str().filter(|mode| matches!(*mode, "proxy" | "direct")) {
                        merged[key] = json!(mode);
                    }
                }
                "proxyUrl" => {
                    if let Some(url) = value.as_str().filter(|url| url.len() <= 2048) {
                        merged[key] = json!(url.trim());
                    }
                }
                "trayValueSource" => {
                    if let Some(source) = value.as_str().filter(|source| matches!(*source, "codex" | "workbuddy")) {
                        merged[key] = json!(source);
                    }
                }
                "enabledProviders" | "refreshMinutes" | "automation" => {
                    merged[key] = value.clone();
                }
                _ => {}
            }
        }
    }
    let mode = merged.get("networkMode").and_then(Value::as_str).unwrap_or("direct");
    let proxy = merged.get("proxyUrl").and_then(Value::as_str).unwrap_or("");
    if mode == "proxy" && validate_proxy_url(proxy).is_err() {
        merged["proxyUrl"] = defaults()["proxyUrl"].clone();
    }
    let enabled = normalize_enabled_providers(merged.get("enabledProviders").cloned().unwrap_or(Value::Null));
    merged["enabledProviders"] = enabled.clone();
    let source = merged.get("trayValueSource").and_then(Value::as_str).unwrap_or("codex").to_string();
    merged["trayValueSource"] = json!(enabled_tray_source(&source, &enabled));
    merged["refreshMinutes"] = normalize_refresh_minutes(merged.get("refreshMinutes").cloned().unwrap_or(Value::Null));
    merged["automation"] = normalize_automation(merged.get("automation").cloned().unwrap_or(Value::Null));
    merged
}


#[cfg(test)]
mod patch_tests {
    use super::*;

    #[test]
    fn account_intervals_upgrade_and_save_independently() {
        let old = read_preferences(&json!({"refreshMinutes":{"codex":2,"workbuddy":3,"feed":10,"models":30}}));
        for key in ["codexList", "workbuddyList"] {
            assert_eq!(old["refreshMinutes"][key], 5);
            assert!(patch_settings(&old, &json!({"refreshMinutes":{key:0}})).is_err());
        }
        let next = patch_settings(&old, &json!({"refreshMinutes":{"codexList":7}})).unwrap();
        let saved = patch_settings(&next, &json!({"refreshMinutes":{"workbuddyList":17}})).unwrap();
        assert_eq!(read_preferences(&saved)["refreshMinutes"], json!({
            "codex":2,"workbuddy":3,"feed":10,"models":30,"codexList":7,"workbuddyList":17
        }));
    }

    #[test]
    fn locked_display_defaults_off_and_preserves_automation() {
        let old = read_preferences(&json!({"openAtLogin":true}));
        assert_eq!(old["keepDisplayOnLock"], false);
        assert!(patch_settings(&old, &json!({"keepDisplayOnLock":"true"})).is_err());
        let on = patch_settings(&old, &json!({"keepDisplayOnLock":true})).unwrap();
        assert_eq!(read_preferences(&on)["keepDisplayOnLock"], true);
        assert_eq!(on["automation"], old["automation"]);
        assert_eq!(patch_settings(&on, &json!({"keepDisplayOnLock":false})).unwrap(), old);
    }

    #[test]
    fn successive_fields_preserve_other_preferences() {
        let previous = defaults();
        let next = patch_settings(&previous, &json!({"refreshMinutes":{"codex":2}})).unwrap();
        let last = patch_settings(&next, &json!({"workbuddy":{"daily":true},"showTrayValue":true})).unwrap();
        assert_eq!(last["refreshMinutes"]["codex"], 2);
        assert_eq!(last["refreshMinutes"]["feed"], previous["refreshMinutes"]["feed"]);
        assert_eq!(last["automation"]["workbuddy"]["daily"], true);
        assert_eq!(last["showTrayValue"], true);
    }

    #[test]
    fn proxy_update_is_validated_as_a_pair() {
        let direct = patch_settings(&defaults(), &json!({"networkMode":"direct","proxyUrl":""})).unwrap();
        assert!(patch_settings(&direct, &json!({"networkMode":"proxy","proxyUrl":"http://"})).is_err());
        let proxy = patch_settings(&direct, &json!({"networkMode":"proxy","proxyUrl":" socks5://127.0.0.1:7890 "})).unwrap();
        assert_eq!(proxy["networkMode"], "proxy");
        assert_eq!(proxy["proxyUrl"], "socks5://127.0.0.1:7890");
        assert!(patch_settings(&proxy, &json!({"enabledProviders":{"codex":false,"workbuddy":false}})).is_err());
    }
}

#[cfg(test)]
mod theme_tests {
    use super::*;

    #[test]
    fn themes_survive_preference_reload_and_old_settings_default_to_pine() {
        assert_eq!(read_preferences(&json!({}))["theme"], "pine");
        let mut preferences = defaults();
        for theme in [
            "pine", "celadon", "aurora", "fjord", "mist", "carbon", "almond", "iris",
            "claret", "yuzu",
        ] {
            preferences = patch_settings(&preferences, &json!({"theme": theme})).unwrap();
            assert_eq!(read_preferences(&preferences)["theme"], theme);
        }
        assert!(patch_settings(&preferences, &json!({"theme": "unknown"})).is_err());
    }
}
