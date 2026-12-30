use crate::store::Store;
use serde_json::{json, Map, Value};

const QUOTAS: &str = "codexAccountQuotas";
const MAX_ACCOUNTS: usize = 32;

const FAILURE_HISTORY: &str = "codexQuotaCheckFailures";
const MAX_FAILURES: usize = 100;

pub fn failure_result(error: &crate::error::AppError) -> Value {
    let stage = match error.status {
        Some(0) => "initialize",
        Some(1) => "account/read",
        Some(2) => "account/rateLimits/read",
        _ => "local",
    };
    json!({"code":error.code, "stage":stage, "response":error.quota_diagnostic})
}

pub fn unavailable_result(quota: &Value) -> Value {
    json!({"status":quota["status"], "response":quota["quotaDiagnostic"]})
}

pub fn log_failure(store: &mut Store, id: Option<&str>, check: &str, result: Value) {
    let mut failures = store.get(FAILURE_HISTORY).as_array().cloned().unwrap_or_default();
    failures.push(json!({
        "at":crate::util::to_iso(crate::util::now_ms()),
        "accountId":id,
        "check":check,
        "result":result
    }));
    if failures.len() > MAX_FAILURES {
        failures.drain(..failures.len() - MAX_FAILURES);
    }
    if let Err(error) = store.set(FAILURE_HISTORY, json!(failures)) {
        eprintln!("MeterNest: could not save Codex quota diagnostic: {error}");
    }
}

fn summarize(account: &Value, sampled_at: i64) -> Value {
    let bucket = account["buckets"].as_array().and_then(|buckets| {
        buckets.iter().find(|bucket| bucket["id"] == "codex").or_else(|| buckets.first())
    });
    let windows = bucket.into_iter()
        .flat_map(|bucket| [&bucket["primary"], &bucket["secondary"]])
        .filter(|window| window["remainingPercent"].is_number())
        .map(|window| json!({
            "remainingPercent":window["remainingPercent"],
            "windowDurationMins":window["windowDurationMins"],
            "resetsAt":window["resetsAt"],
        })).collect::<Vec<_>>();
    json!({
        "sampledAt":sampled_at,"resetCredits":account["resetCredits"],"windows":windows,
        "plan":account["plan"],"buckets":account["buckets"]
    })
}

pub fn has_saved_quota(store: &Store) -> bool {
    store.get(QUOTAS).as_object().is_some_and(|map| !map.is_empty())
}

pub fn startup_view(store: &Store, account_key: &str) -> Option<(Value, i64)> {
    let quotas = store.get(QUOTAS);
    let quota = quotas.get(account_key)?;
    let sampled_at = quota["sampledAt"].as_i64().filter(|at| *at > 0)?;
    let metadata = crate::codex_accounts::saved_accounts(store.codex_accounts_path()).ok()
        .and_then(|accounts| accounts.as_array()?.iter().find(|row| row["id"] == account_key).cloned());
    let fallback = metadata.as_ref().unwrap_or(&Value::Null);
    let buckets = quota["buckets"].as_array().filter(|list| !list.is_empty()).cloned()
        .or_else(|| {
            let windows = quota["windows"].as_array()?;
            let mut windows = windows.iter().filter(|window| window["remainingPercent"].is_number());
            Some(vec![json!({"id":"codex","primary":windows.next()?, "secondary":windows.next()})])
        })?;
    let field = |name: &str, legacy: &str| quota[name].as_str().filter(|s| !s.is_empty())
        .or_else(|| fallback[legacy].as_str()).unwrap_or("");
    Some((json!({
        "status":"ready","identity":field("identity","email"),"plan":field("plan","plan"),
        "resetCredits":quota["resetCredits"],"buckets":buckets,
    }), sampled_at))
}

// Keep evidence of an active window across intervening overview and polling reads.
fn used_window_end(previous: &Value, current: &Value, at: i64) -> Option<i64> {
    for sample in [current, previous] {
        let Some(window) = sample["windows"].as_array()?.iter()
            .find(|w| w["windowDurationMins"].as_f64() == Some(300.0)) else { return None };
        let end = (window["resetsAt"].as_f64()? * 1000.0) as i64;
        let remaining = window["remainingPercent"].as_f64()?;
        // Tiny warm-ups can establish a fixed window while usage still rounds to zero.
        if (0.0..100.0).contains(&remaining) || (remaining == 100.0 && sample["pendingWindow"] == false) {
            return (end > at).then_some(end);
        }
        if remaining != 100.0 || sample["pendingWindow"] != true {
            return None;
        }
    }
    previous["usedWindowEnd"].as_i64().filter(|end| *end > at)
}

pub(crate) fn prior_used_window(store: &Store, id: &str) -> Option<(i64, i64)> {
    let quotas = store.get(QUOTAS);
    let row = &quotas[id];
    Some((row["usedWindowEnd"].as_i64()?, row["usedWindowSample"].as_i64()?))
}

fn save_summary(store: &mut Store, id: &str, mut quota: Value) -> Value {
    let mut quotas = store.get(QUOTAS).as_object().cloned().unwrap_or_default();
    if !quotas.contains_key(id) && quotas.len() >= MAX_ACCOUNTS {
        prune(&mut quotas);
    }
    let previous = quotas.get(id).unwrap_or(&Value::Null);
    let at = quota["sampledAt"].as_i64().unwrap_or(0);
    let end = used_window_end(previous, &quota, at);
    quota["usedWindowEnd"] = json!(end);
    quota["usedWindowSample"] = if end.is_none() {
        Value::Null
    } else if quota["pendingWindow"] != true {
        json!(at)
    } else if previous["pendingWindow"] == true {
        previous["usedWindowSample"].clone()
    } else {
        previous["sampledAt"].clone()
    };
    quotas.insert(id.to_owned(), quota.clone());
    if let Err(error) = store.set(QUOTAS, Value::Object(quotas)) {
        eprintln!("MeterNest: could not save Codex quota history: {error}");
    }
    quota
}

pub fn remember_and_publish(core: &mut crate::core::Core, id: &str, account: &Value, sampled_at: i64) {
    super::subscription::refresh(core, Some(id), account["plan"].as_str().unwrap_or(""), false);
    publish_full(core, id, account, sampled_at);
}

// Explicit list refresh already requested the subscription for every account.
pub fn publish_full(core: &mut crate::core::Core, id: &str, account: &Value, sampled_at: i64) {
    let quota = summarize(account, sampled_at);
    let quota = sync_summary(core, id, account, sampled_at, quota);
    publish(core, id, quota);
}

// A panel click updates usage, without replacing plan or reset-credit metadata.
fn merge_windows(previous: &Value, account: &Value, sampled_at: i64) -> Value {
    let mut quota = previous.clone();
    let mut fresh = summarize(account, sampled_at);
    for key in ["windows", "buckets", "sampledAt"] {
        quota[key] = fresh[key].take();
    }
    quota
}

pub fn publish_windows(core: &mut crate::core::Core, id: &str, account: &Value, sampled_at: i64) {
    let previous = core.store.get(QUOTAS);
    let quota = merge_windows(&previous[id], account, sampled_at);
    let quota = sync_summary(core, id, account, sampled_at, quota);
    publish(core, id, quota);
}

fn sync_summary(core: &mut crate::core::Core, id: &str, account: &Value, at: i64, mut quota: Value) -> Value {
    quota["pendingWindow"] = json!(crate::automations::scheduler::sync_quota(core, id, account, at));
    save_summary(&mut core.store, id, quota)
}

fn publish(core: &crate::core::Core, id: &str, mut quota: Value) {
    quota["cached"] = json!(core.monitor.codex_quota_session.as_ref().is_none_or(|session| session.account_key != id));
    if core.monitor.panel_created && quota["cached"] == true {
        if let Some(panel) = core.app.get_webview_window("panel") {
            let _ = panel.emit("codex-monitor-updated", crate::monitor::snapshot(core));
        }
    }
    for settings in crate::windows::settings_windows(core) {
        let _ = settings.emit("meternest-codex-account-quota", json!({"id":id,"quota":quota}));
    }
}

fn prune(quotas: &mut Map<String, Value>) {
    let mut order: Vec<_> = quotas.iter()
        .map(|(id, quota)| (quota["sampledAt"].as_i64().unwrap_or(0), id.clone()))
        .collect();
    order.sort_unstable();
    for (_, id) in order.into_iter().take(quotas.len().saturating_sub(MAX_ACCOUNTS - 1)) {
        quotas.remove(&id);
    }
}

pub fn attach(store: &Store, catalog: &mut Value) {
    super::subscription::attach(store, catalog);
    let quotas = store.get(QUOTAS);
    for list in ["accounts", "detected"] {
        if let Some(rows) = catalog[list].as_array_mut() {
            for row in rows {
                if let Some(quota) = row["id"].as_str().and_then(|id| quotas.get(id)) {
                    let mut quota = quota.clone();
                    quota["cached"] = json!(true);
                    row["quota"] = quota;
                }
            }
        }
    }
}

pub fn forget(store: &mut Store, id: &str) {
    let mut quotas = store.get(QUOTAS);
    if quotas.as_object_mut().and_then(|entries| entries.remove(id)).is_some() {
        if let Err(error) = store.set(QUOTAS, quotas) {
            eprintln!("MeterNest: could not remove Codex quota history: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn used_window_survives_intermediate_pending_samples_only_until_expiry() {
        let used = json!({"windows":[{"windowDurationMins":300,"remainingPercent":53,"resetsAt":900}]});
        let mut full = json!({"windows":[{"windowDurationMins":300,"remainingPercent":100,"resetsAt":18500}],"pendingWindow":true});
        assert_eq!(used_window_end(&used, &full, 500000), Some(900000));
        full["usedWindowEnd"] = json!(900000);
        assert_eq!(used_window_end(&full, &full, 600000), Some(900000));
        assert_eq!(used_window_end(&full, &full, 900000), None);
        full["pendingWindow"] = json!(false);
        assert_eq!(used_window_end(&used, &full, 500000), Some(18500000));
        let pending = json!({"windows":[{"windowDurationMins":300,"remainingPercent":100,"resetsAt":21000}],"pendingWindow":true});
        assert_eq!(used_window_end(&full, &pending, 3000000), Some(18500000));
        assert_eq!(used_window_end(&Value::Null, &pending, 3000000), None);
    }


    #[test]
    fn panel_refresh_only_replaces_usage_and_sample_time() {
        let old = json!({"plan":"Plus","resetCredits":1,"sampledAt":5});
        let usage = json!({"plan":"Pro","resetCredits":0,"buckets":[{"id":"codex",
            "primary":{"windowDurationMins":300,"remainingPercent":42,"resetsAt":123},
            "secondary":{"windowDurationMins":10080,"remainingPercent":33,"resetsAt":456}
        }]});
        let updated = merge_windows(&old, &usage, 10);
        assert_eq!(updated["plan"], "Plus");
        assert_eq!(updated["resetCredits"], 1);
        assert_eq!(updated["windows"][0]["remainingPercent"], 42);
        assert_eq!(updated["windows"][1]["resetsAt"], 456);
        assert_eq!(updated["sampledAt"], 10);
        assert_eq!(updated["buckets"], usage["buckets"]);
        assert!(merge_windows(&Value::Null, &usage, 10)["plan"].is_null());
    }

    #[test]
    fn keeps_each_accounts_quota_and_preserves_missing_windows() {
        let fixture = super::super::login::Profile::create().unwrap();
        let mut store = Store::open_at(fixture.0.join("settings.json")).unwrap();
        let usage = json!({
            "identity": "fixture@example.test", "resetCredits": 0,
            "buckets": [
                {"id":"model-specific","primary":{"remainingPercent":10}},
                {"id":"codex","primary":{
                    "remainingPercent":95,"windowDurationMins":10080,"resetsAt":1830000000
                },"secondary":null}
            ],
        });
        save_summary(&mut store, "one", summarize(&usage, 10));
        save_summary(&mut store, "two", summarize(&json!({}), 20));
        let mut catalog = json!({
            "accounts":[{"id":"one"},{"id":"two"}], "detected":[{"id":"unknown"}]
        });
        attach(&store, &mut catalog);
        let first = &catalog["accounts"][0]["quota"];
        assert_eq!(first["windows"].as_array().unwrap().len(), 1);
        assert_eq!(first["windows"][0]["remainingPercent"], 95);
        assert_eq!(first["resetCredits"], 0);
        assert_eq!(catalog["accounts"][1]["quota"]["windows"], json!([]));
        assert!(catalog["detected"][0].get("quota").is_none());
        assert!(first.get("identity").is_none());
        let (preview, sampled_at) = startup_view(&store, "one").unwrap();
        assert_eq!(sampled_at, 10);
        assert_eq!(preview["buckets"][1]["primary"]["remainingPercent"], 95);
        assert!(preview.get("quotaSample").is_none());
        assert!(startup_view(&store, "two").is_none());
        assert!(startup_view(&store, "unknown").is_none());
    }
}
