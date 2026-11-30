#[cfg(target_os = "windows")]
use crate::error::AppError;
use serde_json::{json, Value};
use std::{fs, io::Read, path::Path};
#[cfg(target_os = "windows")]
use std::{path::PathBuf, time::Duration};
#[cfg(target_os = "windows")]
use winreg::{enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY}, RegKey};

const CACHE: &str = "acc-product-config-v3";
const MAX_BYTES: usize = 2 * 1024 * 1024;

#[cfg(target_os = "windows")]
fn config_dir() -> Option<PathBuf> {
    std::env::var_os("WORKBUDDY_CONFIG_DIR").map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| dirs::home_dir().map(|home| home.join(".workbuddy")))
}

fn cache_name(name: &str) -> bool {
    let Some(suffix) = name.strip_prefix(CACHE).and_then(|name| name.strip_suffix(".json")) else {
        return false;
    };
    suffix.is_empty() || suffix.strip_prefix('-').is_some_and(|suffix| {
        !suffix.is_empty() && suffix.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    })
}

fn read_json(path: &Path) -> Option<Value> {
    if !fs::symlink_metadata(path).ok()?.file_type().is_file() {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take((MAX_BYTES + 1) as u64).read_to_end(&mut bytes).ok()?;
    if bytes.len() > MAX_BYTES {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

fn model_cache(directory: &Path) -> Option<(Value, std::time::SystemTime)> {
    let mut candidates: Vec<_> = fs::read_dir(directory.join("cache")).ok()?.flatten()
        .filter_map(|entry| {
            if !cache_name(entry.file_name().to_str()?) {
                return None;
            }
            entry.metadata().ok()?.modified().ok().map(|modified| (modified, entry.path()))
        })
        .collect();
    candidates.sort_unstable_by(|a, b| b.cmp(a));
    for (modified, path) in candidates {
        let Some(config) = read_json(&path) else { continue };
        if !config["models"].as_array().is_some_and(|models| models.len() <= 1000 && !models.is_empty()) {
            continue;
        }
        // Pass only model-display fields through the bridge. This cache is a snapshot of the last client configuration.
        let catalog = ["models", "agents", "productFeatures", "availableModels", "productFeaturesConfig", "modelPromotions", "modelTiers"]
            .into_iter()
            .filter_map(|key| config.get(key).map(|value| (key.to_owned(), value.clone())))
            .collect::<serde_json::Map<_, _>>();
        return Some((Value::Object(catalog), modified));
    }
    None
}

#[cfg(target_os = "windows")]
fn executable(path: PathBuf) -> Option<PathBuf> {
    let path = if path.is_dir() { path.join("WorkBuddy.exe") } else { path };
    (path.is_absolute() && path.file_name().is_some_and(|name| name.eq_ignore_ascii_case("WorkBuddy.exe"))
        && path.is_file()).then_some(path)
}

#[cfg(target_os = "windows")]
fn installed() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("METERNEST_WORKBUDDY_PATH").and_then(|path| executable(path.into())) {
        return Some(path);
    }
    const APP_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths\WorkBuddy.exe";
    const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let root = RegKey::predef(root);
        for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
            let flags = KEY_READ | view;
            if let Some(path) = root.open_subkey_with_flags(APP_PATH, flags).ok()
                .and_then(|key| key.get_value::<String, _>("").ok())
                .and_then(|path| executable(PathBuf::from(path.trim().trim_matches('"'))))
            {
                return Some(path);
            }
            let Ok(uninstall) = root.open_subkey_with_flags(UNINSTALL, flags) else { continue };
            for name in uninstall.enum_keys().flatten() {
                let Ok(key) = uninstall.open_subkey_with_flags(name, flags) else { continue };
                let display: String = key.get_value("DisplayName").unwrap_or_default();
                if !(display.eq_ignore_ascii_case("WorkBuddy")
                    || display.to_ascii_lowercase().strip_prefix("workbuddy ").is_some_and(|version| version.starts_with(|c: char| c.is_ascii_digit())))
                {
                    continue;
                }
                for field in ["InstallLocation", "DisplayIcon"] {
                    let Ok(raw) = key.get_value::<String, _>(field) else { continue };
                    let raw = raw.trim();
                    let path = raw.rsplit_once(',').filter(|(_, index)| index.trim().parse::<i32>().is_ok()).map_or(raw, |(path, _)| path);
                    if let Some(path) = executable(PathBuf::from(path.trim().trim_matches('"'))) {
                        return Some(path);
                    }
                }
                // Some installers only register the uninstaller. Its parent may contain WorkBuddy.exe.
                if let Ok(raw) = key.get_value::<String, _>("UninstallString") {
                    let candidate = raw.trim().trim_start_matches('"');
                    if let Some(end) = candidate.to_ascii_lowercase().find(".exe") {
                        if let Some(path) = Path::new(&candidate[..end + 4]).parent().and_then(|dir| executable(dir.to_owned())) {
                            return Some(path);
                        }
                    }
                }
            }
        }
    }
    [
        dirs::data_local_dir().map(|dir| dir.join("Programs/WorkBuddy")),
        std::env::var_os("ProgramFiles").map(|dir| PathBuf::from(dir).join("WorkBuddy")),
        std::env::var_os("ProgramFiles(x86)").map(|dir| PathBuf::from(dir).join("WorkBuddy")),
    ].into_iter().flatten().find_map(executable)
}

#[cfg(target_os = "windows")]
pub async fn models() -> Result<(Value, String), AppError> {
    tokio::task::spawn_blocking(|| {
        if let Some((catalog, modified)) = config_dir().and_then(|dir| model_cache(&dir)) {
            return Ok((catalog, chrono::DateTime::<chrono::Utc>::from(modified).to_rfc3339()));
        }
        Err(AppError::message(if installed().is_some() {
            "未找到 WorkBuddy 模型缓存，请打开 WorkBuddy 后刷新。"
        } else {
            "未找到 WorkBuddy 模型缓存，请安装并打开 WorkBuddy 后刷新。"
        }))
    }).await.map_err(|_| AppError::message("无法读取 WorkBuddy 模型缓存。"))?
}

#[cfg(target_os = "windows")]
fn account_snapshot() -> Option<Value> {
    let root = config_dir()?;
    let snapshot = read_json(&root.join("storage/skeleton/account-snapshot.json"))?;
    let edition = snapshot["primary"]["editionType"].as_str()?;
    let plan = match edition {
        "free" => "体验版",
        "pro" => "Pro",
        _ => "WorkBuddy",
    };
    Some(json!({ "status": "unavailable", "plan": plan }))
}

#[cfg(target_os = "windows")]
const BALANCE_UNAVAILABLE: &str = "本机 WorkBuddy 缓存未提供可读取的积分余额和明细。";

#[cfg(target_os = "windows")]
pub async fn credits() -> Result<super::WorkBuddyResult, AppError> {
    if std::env::var("METERNEST_WORKBUDDY_MAGPIE").as_deref() != Ok("1") {
        if let Ok(Some(account)) = tokio::task::spawn_blocking(account_snapshot).await {
            return Ok(super::WorkBuddyResult::Credits(account));
        }
        return Err(AppError::message(BALANCE_UNAVAILABLE));
    }
    let response = async {
        let client = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(4)).build()?;
        let mut response = client.get("http://127.0.0.1:3425/v1/magpie/quotas?kept=1").send().await?.error_for_status()?;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            if bytes.len() + chunk.len() > MAX_BYTES {
                return Ok::<_, reqwest::Error>(None);
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(serde_json::from_slice::<Value>(&bytes).ok().and_then(|body| balance(&body)))
    }.await;
    match response {
        Ok(Some(account)) => Ok(super::WorkBuddyResult::Credits(account)),
        _ => Err(AppError::message("未能从本机 Magpie 读取单一 WorkBuddy 账号的积分缓存。")),
    }
}

fn balance(document: &Value) -> Option<Value> {
    let cards = document.as_array()?;
    let mut local = cards.iter().filter(|card| {
        card["provider"].as_str() == Some("workbuddy")
            && card["kind"].as_str() == Some("subscription")
            && card["from"].as_str().unwrap_or("").is_empty()
    });
    let card = local.next()?;
    if local.next().is_some() {
        return None;
    }
    let cached = card["asOf"].as_str().or_else(|| card["readAt"].as_str())?;
    let windows = card["windows"].as_array()?;
    let by_name = |name: &str| {
        let mut matching = windows.iter().filter(|window| window["name"] == name && window["unit"] == "credits");
        let window = matching.next()?;
        if matching.next().is_some() {
            return None;
        }
        if let Some(left) = window["balance"].as_f64().filter(|left| *left >= 0.0) {
            return Some(left);
        }
        let limit = window["limit"].as_f64().filter(|limit| *limit >= 0.0)?;
        Some((limit - window["amount"].as_f64().unwrap_or(0.0)).clamp(0.0, limit))
    };
    let base = by_name("Credits");
    let extra = by_name("Extra credits");
    let prepaid = by_name("Prepaid credits");
    let total = by_name("Total credits").or_else(|| {
        [base, extra, prepaid].into_iter().flatten().reduce(|sum, left| sum + left)
    }).filter(|value| value.is_finite())?;
    Some(json!({
        "status": "ready",
        "identity": card["user"].as_str().unwrap_or("WorkBuddy"),
        "plan": card["plan"].as_str().unwrap_or("WorkBuddy"),
        "balance": total,
        "creditSource": "Magpie",
        "creditReadAt": cached
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_versioned_local_model_caches() {
        for name in ["acc-product-config-v3.json", "acc-product-config-v3-17-abcd.json"] {
            assert!(cache_name(name));
        }
        for name in ["acc-product-config-v30.json", "acc-product-config-v3-.json", "acc-product-config-v3.json.backup"] {
            assert!(!cache_name(name));
        }
    }

    #[test]
    fn skips_invalid_model_cache_and_keeps_readable_catalog_fields() {
        let folder = tempfile_path();
        let cache = folder.join("cache");
        fs::create_dir_all(&cache).unwrap();
        let valid = json!({
            "models": [{ "id": "model-a", "credits": "×1.25" }],
            "modelPromotions": [{ "discount": { "factor": 0.8 } }],
            "unrelated": "omitted"
        });
        fs::write(cache.join("acc-product-config-v3-a.json"), valid.to_string()).unwrap();
        fs::write(cache.join("acc-product-config-v3-z.json"), b"broken json").unwrap();
        let (catalog, _) = model_cache(&folder).unwrap();
        assert_eq!(catalog["models"], valid["models"]);
        assert_eq!(catalog["modelPromotions"], valid["modelPromotions"]);
        assert!(catalog.get("unrelated").is_none());
        fs::remove_dir_all(folder).unwrap();
    }

    fn tempfile_path() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("meternest-workbuddy-test-{:016x}", rand::random::<u64>()))
    }

    #[test]
    fn uses_total_once_and_rejects_ambiguous_accounts() {
        let card = json!({
            "provider": "workbuddy", "kind": "subscription", "readAt": "2026-11-27T09:26:00Z",
            "windows": [
                {"name": "Credits", "unit": "credits", "limit": 1000, "amount": 300},
                {"name": "Extra credits", "unit": "credits", "balance": 42},
                {"name": "Total credits", "unit": "credits", "limit": 1042, "amount": 300}
            ]
        });
        assert_eq!(balance(&json!([card.clone()])).unwrap()["balance"], 742.0);
        assert!(balance(&json!([card.clone(), card])).is_none());
    }
}
