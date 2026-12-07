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
    json!({"sampledAt":sampled_at,"resetCredits":account["resetCredits"],"windows":windows})
}

pub fn remember(store: &mut Store, id: &str, account: &Value, sampled_at: i64) -> Value {
    let quota = summarize(account, sampled_at);
    let mut quotas = store.get(QUOTAS).as_object().cloned().unwrap_or_default();
    if !quotas.contains_key(id) && quotas.len() >= MAX_ACCOUNTS {
        prune(&mut quotas);
    }
    quotas.insert(id.to_owned(), quota.clone());
    if let Err(error) = store.set(QUOTAS, Value::Object(quotas)) {
        eprintln!("MeterNest: could not save Codex quota history: {error}");
    }
    quota
}

pub fn remember_and_publish(core: &mut crate::core::Core, id: &str, account: &Value, sampled_at: i64) {
    let mut quota = remember(&mut core.store, id, account, sampled_at);
    quota["cached"] = json!(core.monitor.codex_quota_session.as_ref().is_none_or(|session| session.account_key != id));
    if let Some(settings) = core.app.get_webview_window("settings") {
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
        remember(&mut store, "one", &usage, 10);
        remember(&mut store, "two", &json!({}), 20);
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
    }
}
