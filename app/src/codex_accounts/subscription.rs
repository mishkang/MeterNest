//! Subscription dates are independent of usage windows and token expiry.
use super::{credentials_from_json, read_home, saved_read};
use crate::automations::codex_client::{codex_home, Credentials};
use crate::core::Core;
use crate::store::Store;
use crate::util::{http_client, now_ms};
use serde_json::{json, Value};
use std::time::Duration;

const KEY: &str = "codexSubscriptions";
const RETRY_MS: i64 = 3_600_000;
static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(3);

fn plan(name: &str) -> String {
    match name.to_ascii_lowercase().as_str() {
        "team" | "business" => "Business",
        "plus" => "Plus",
        "pro" => "Pro",
        "go" => "Go",
        "free" => "Free",
        "enterprise" => "Enterprise",
        "edu" => "Edu",
        _ => name,
    }
    .to_owned()
}

fn parse(data: &Value, workspace: &str, now: i64) -> Option<Value> {
    if data["account_id"]
        .as_str()
        .is_some_and(|id| id != workspace)
    {
        return None;
    }
    let tier = plan(data["plan_type"].as_str()?);
    let until = if tier == "Free" {
        None
    } else {
        if tier.is_empty() || data["is_active"] == false {
            return None;
        }
        let date = chrono::DateTime::parse_from_rfc3339(data["active_until"].as_str()?).ok()?;
        if date.timestamp_millis() <= now {
            return None;
        }
        Some(date.timestamp_millis())
    };
    Some(json!({"plan":tier,"subscriptionUntil":until,"fetchedAt":now}))
}

async fn fetch(auth: &Credentials, proxy: &str) -> Option<Value> {
    let mut response = http_client(proxy, Duration::from_secs(12))
        .ok()?
        .get("https://chatgpt.com/backend-api/subscriptions")
        .query(&[("account_id", &auth.account_id)])
        .header("ChatGPT-Account-ID", &auth.account_id)
        .header("Accept", "application/json")
        .header(
            "User-Agent",
            concat!("MeterNest/", env!("CARGO_PKG_VERSION")),
        )
        .bearer_auth(&auth.token)
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if bytes.len() + chunk.len() > 512 * 1024 {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    parse(
        &serde_json::from_slice(&bytes).ok()?,
        &auth.account_id,
        now_ms(),
    )
}

// Read only. Never rotate credentials or switch the native account for this request.
fn credentials(id: &str) -> Option<Credentials> {
    let matching = |raw: String| {
        credentials_from_json(&raw, true)
            .ok()
            .filter(|auth| auth.account_key == id)
    };
    if let Some(auth) = read_home(&codex_home()).ok().flatten().and_then(matching) {
        return Some(auth);
    }
    if let Some(auth) = saved_read(id).ok().flatten().and_then(matching) {
        return Some(auth);
    }
    let home = dirs::home_dir()?;
    super::homes(&home, &codex_home())
        .iter()
        .skip(1)
        .find_map(|path| read_home(path).ok().flatten().and_then(matching))
}

fn due(row: &Value, cache: &Value, observed: &str, force: bool, now: i64) -> bool {
    if force {
        return true;
    }
    if cache["retryAt"].as_i64().is_some_and(|at| at > now) {
        return false;
    }
    if cache["retryAt"].is_number() {
        return true;
    }
    let last = cache["observed"]
        .as_str()
        .or_else(|| row["plan"].as_str())
        .unwrap_or("");
    if !observed.is_empty() && plan(last) != plan(observed) {
        return true;
    }
    let source = if cache["fetchedAt"].is_number() {
        cache
    } else {
        row
    };
    source["plan"] != "Free"
        && source["subscriptionUntil"]
            .as_i64()
            .is_none_or(|ms| ms <= now)
}

fn record(state: &mut Value, id: &str, observed: &str, result: Option<Value>, now: i64) -> bool {
    if let Some(mut value) = result {
        value["observed"] = json!(observed);
        state[id] = value;
        true
    } else {
        state[id]["retryAt"] = json!(now + RETRY_MS);
        false
    }
}

pub fn attach(store: &Store, catalog: &mut Value) {
    let cache = store.get(KEY);
    for row in catalog["accounts"].as_array_mut().into_iter().flatten() {
        let Some(saved) = row["id"].as_str().and_then(|id| cache.get(id)) else {
            continue;
        };
        if saved["fetchedAt"].is_number() {
            row["subscriptionUntil"] = saved["subscriptionUntil"].clone();
            row["plan"] = saved["plan"].clone();
        }
    }
}

pub fn forget(core: &mut Core, id: &str) {
    core.monitor.subscription_requests.remove(id);
    let mut cache = core.store.get(KEY);
    if cache
        .as_object_mut()
        .and_then(|map| map.remove(id))
        .is_some()
    {
        let _ = core.store.set(KEY, cache);
    }
}

pub fn refresh(core: &mut Core, target: Option<&str>, observed: &str, force: bool) {
    if core.monitor.disposed || !core.monitor.network || !crate::monitor::enabled(core, "codex") {
        return;
    }
    let Ok(rows) = super::saved_accounts(core.store.codex_accounts_path()) else {
        return;
    };
    let cache = core.store.get(KEY);
    for row in rows.as_array().into_iter().flatten() {
        let Some(id) = row["id"].as_str() else {
            continue;
        };
        if target.is_some_and(|t| t != id)
            || row["needsLogin"] == true
            || core.monitor.subscription_requests.contains_key(id)
        {
            continue;
        }
        let observed = if observed.is_empty() {
            cache[id]["observed"]
                .as_str()
                .or_else(|| row["plan"].as_str())
                .unwrap_or("")
        } else {
            observed
        };
        if !due(row, &cache[id], observed, force, now_ms()) {
            continue;
        }
        let observed = plan(observed);
        let id = id.to_owned();
        let request = rand::random::<u64>();
        core.monitor
            .subscription_requests
            .insert(id.clone(), request);
        let proxy = core.proxy_url();
        let handle = core.handle.clone();
        handle.clone().spawn_task(async move {
            let _permit = SLOTS.acquire().await.ok();
            let key = id.clone();
            let auth = tokio::task::spawn_blocking(move || credentials(&key))
                .await
                .ok()
                .flatten();
            let result = match auth {
                Some(auth) => fetch(&auth, &proxy).await,
                None => None,
            };
            handle.post_job(Box::new(move |core| {
                if core.monitor.subscription_requests.get(&id) != Some(&request) {
                    return;
                }
                core.monitor.subscription_requests.remove(&id);
                if core.monitor.disposed || core.proxy_url() != proxy {
                    return;
                }
                let mut state = core.store.get(KEY);
                let success = record(&mut state, &id, &observed, result, now_ms());
                if core.store.set(KEY, state.clone()).is_err() {
                    return;
                }
                if success {
                    crate::automations::scheduler::arm(core);
                    if let Some(window) = core.app.get_webview_window("settings") {
                        let mut event = state[&id].clone();
                        event["id"] = json!(id);
                        let _ = window.emit("meternest-codex-subscription", event);
                    }
                }
            }));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subscription_end_is_not_entitlement_expiry() {
        let mut data = json!({"plan_type":"plus","active_until":"2027-01-16T03:37:30Z",
            "entitlement":{"expires_at":"2027-01-16T09:37:30Z"}});
        let result = parse(&data, "one", 0).unwrap();
        assert_eq!(result["plan"], "Plus");
        assert_eq!(
            result["subscriptionUntil"],
            chrono::DateTime::parse_from_rfc3339("2027-01-16T11:37:30+08:00")
                .unwrap()
                .timestamp_millis()
        );
        data["account_id"] = json!("two");
        assert!(parse(&data, "one", 0).is_none());
        data["active_until"] = Value::Null;
        assert!(parse(&data, "two", 0).is_none());
    }

    #[test]
    fn retry_and_manual_rules() {
        let row = json!({"plan":"Plus","subscriptionUntil":100});
        let cached =
            json!({"plan":"Plus","observed":"Plus","subscriptionUntil":500,"fetchedAt":90});
        assert!(!due(&row, &cached, "plus", false, 200));
        assert!(due(&row, &cached, "pro", false, 200));
        assert!(due(&row, &cached, "plus", false, 501));
        assert!(due(&row, &Value::Null, "plus", false, 101));
        assert!(!due(&row, &Value::Null, "plus", false, 50));
        let failed = json!({"retryAt":600});
        assert!(!due(&row, &failed, "plus", false, 599));
        assert!(due(&row, &failed, "plus", true, 599));
        assert!(due(&row, &failed, "plus", false, 600));
    }

    #[test]
    fn cached_renewal_survives_failure_and_only_updates_matching_row() {
        let profile = super::super::login::Profile::create().unwrap();
        let mut store = Store::open_at(profile.0.join("prefs.json")).unwrap();
        let mut state = Value::Null;
        let value = json!({"plan":"Plus","subscriptionUntil":500,"fetchedAt":50});
        assert!(record(&mut state, "one", "Plus", Some(value), 50));
        assert!(!record(&mut state, "one", "Plus", None, 100));
        assert_eq!(state["one"]["retryAt"], 3_600_100);
        store.set(KEY, state).unwrap();
        let mut rows = json!({"accounts":[{"id":"one","subscriptionUntil":10},{"id":"two","subscriptionUntil":20}]});
        attach(&store, &mut rows);
        assert_eq!(rows["accounts"][0]["subscriptionUntil"], 500);
        assert_eq!(rows["accounts"][1]["subscriptionUntil"], 20);
    }

    #[tokio::test]
    #[ignore = "read-only live check using the current Codex session"]
    async fn live_current_account() {
        let auth = crate::automations::codex_client::read_credentials()
            .await
            .unwrap();
        let auth = credentials(&auth.account_key).expect("missing current account");
        let value = fetch(
            &auth,
            &std::env::var("METERNEST_TEST_PROXY").unwrap_or_default(),
        )
        .await
        .unwrap();
        println!(
            "plan={} until={}",
            value["plan"], value["subscriptionUntil"]
        );
    }
}
