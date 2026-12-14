use super::*;
use crate::codex_accounts::{self, AutomationProfile};

const CONFIGS: &str = "codexAccountAutomation";

#[derive(Default)]
pub(super) struct Background {
    pub(super) running: Option<String>,
    sending: bool,
    last_poll: HashMap<String, i64>,
    next_check: HashMap<String, i64>,
    support: HashMap<String, Value>,
    messages: HashMap<String, String>,
}

fn configured(core: &Core) -> Map<String, Value> {
    core.store.get(CONFIGS).as_object().cloned().unwrap_or_default()
}

pub fn preferences(core: &Core, id: &str) -> Value {
    configured(core).remove(id).unwrap_or_else(|| crate::prefs::default_automation()["codex"].clone())
}

pub(super) fn native_id(core: &Core) -> Option<&str> {
    core.scheduler.display_keys.get("codex").and_then(Option::as_deref)
}

fn migrate_preferences(prefs: &mut Value, entries: &mut Map<String, Value>, id: &str) -> bool {
    let legacy = prefs["automation"]["codex"].clone();
    let defaults = crate::prefs::default_automation()["codex"].clone();
    let normalize = |codex: &Value| crate::prefs::normalize_automation(json!({"codex":codex}))["codex"].clone();
    if legacy.is_null() || normalize(&legacy) == normalize(&defaults) {
        return false;
    }
    entries.entry(id.to_owned()).or_insert(legacy);
    prefs["automation"]["codex"] = defaults;
    true
}

pub(super) fn migrate(core: &mut Core, id: &str) {
    let mut prefs = core.prefs();
    let mut entries = configured(core);
    if migrate_preferences(&mut prefs, &mut entries, id)
        && core.store.set_all([("preferences", prefs.clone()), (CONFIGS, json!(entries))]).is_ok() {
        core.scheduler.preferences = prefs;
    }
}

pub fn set(core: &mut Core, id: &str, value: Value) -> Result<(), AppError> {
    let input = json!({"codex":value, "workbuddy":{"daily":false}});
    let new = crate::prefs::validate_automation(input).map_err(AppError::message)?["codex"].clone();
    if enabled(&new, "wake") && !enabled(&super::super::system_wake::snapshot(core), "installed") {
        return Err(AppError::message("请先授权安装系统唤醒组件"));
    }
    let mut entries = configured(core);
    entries.insert(id.into(), new);
    core.store.set(CONFIGS, json!(entries))?;
    core.scheduler.background.next_check.remove(id);
    if native_id(core) == Some(id) {
        core.scheduler.codex_ready_scan = true;
        if !core.scheduler.busy_manual.get("codex").copied().unwrap_or(false) {
            *core.scheduler.epochs.get_mut("codex").unwrap() += 1;
        }
    }
    publish(core);
    tick(core);
    Ok(())
}

pub fn forget(core: &mut Core, id: &str) {
    let mut entries = configured(core);
    if entries.remove(id).is_some() {
        let _ = core.store.set(CONFIGS, json!(entries));
    }
    core.scheduler.background.next_check.remove(id);
    core.scheduler.background.last_poll.remove(id);
    core.scheduler.background.messages.remove(id);
    core.scheduler.background.support.remove(id);
    publish(core);
}

pub fn clear_wake(core: &mut Core) -> Result<(), AppError> {
    let mut prefs = core.prefs();
    let mut entries = configured(core);
    for value in entries.values_mut() {
        value["wake"] = json!(false);
    }
    prefs["automation"]["codex"]["wake"] = json!(false);
    core.store.set_all([("preferences", prefs.clone()), (CONFIGS, json!(entries))])?;
    core.scheduler.preferences = prefs;
    publish(core);
    Ok(())
}

fn enabled(config: &Value, field: &str) -> bool {
    config[field].as_bool().unwrap_or(false)
}

fn active(config: &Value) -> bool {
    enabled(config, "onReset") || enabled(config, "daily")
}

fn native_busy(core: &Core) -> bool {
    enabled(&core.scheduler.state["codex"], "checking") || core.scheduler.busy.get("codex") == Some(&true)
}

fn next_task(config: &Value, history: &Value, now: i64) -> Option<i64> {
    let times = config["times"].as_array().into_iter().flatten()
        .filter(|_| enabled(config, "daily"))
        .filter_map(|clock| next_local_slot(now, clock.as_str()?));
    let windows = ["windowEnd", "weeklyWindowEnd"].into_iter()
        .filter(|_| enabled(config, "onReset"))
        .filter_map(|field| history[field].as_i64().filter(|end| *end > now));
    times.chain(windows).min()
}

fn next_background_check(task: Option<i64>, last_poll: Option<i64>, interval: i64,
    now: i64, settle: i64, online: bool, wake_only: bool) -> Option<i64> {
    if wake_only { return task; }
    let poll = online.then(|| last_poll.map_or(now, |at| at.saturating_add(interval)));
    task.into_iter().chain(poll).min().map(|at| at.max(settle))
}

fn candidates(core: &Core, now: i64, wake_only: bool) -> Vec<(i64, String)> {
    if !scheduler_enabled(core, "codex") || core.scheduler.disposed
        || (!wake_only && (core.scheduler.background.running.is_some() || native_busy(core)
            || super::super::system_wake::waiting_for_scheduled_resume(core))) {
        return Vec::new();
    }
    let settle = super::super::system_wake::settling_deadline(core, now).unwrap_or(0);
    let configs = configured(core);
    if wake_only && configs.is_empty() { return Vec::new(); }
    let Ok(catalog) = codex_accounts::saved_accounts(core.store.codex_accounts_path()) else { return Vec::new() };
    catalog.as_array().into_iter().flatten().filter_map(|row| {
        let id = row["id"].as_str()?;
        if native_id(core) == Some(id) || enabled(row, "needsLogin") { return None; }
        let task = configs.get(id).filter(|config| active(config)).and_then(|config| {
            if wake_only && !enabled(config, "wake") { return None; }
            let history = record_const(core, "codex", id);
            let due = next_task(config, &history, now);
            if wake_only { due } else { Some(check_at(core, id, config, &history, now, due)) }
        });
        let at = next_background_check(task, core.scheduler.background.last_poll.get(id).copied(),
            crate::monitor::interval_of(core, "codex"), now, settle, core.monitor.network, wake_only)?;
        Some((at, id.to_owned()))
    }).collect()
}

pub(super) fn background_deadline(core: &Core, now: i64, wake_only: bool) -> Option<i64> {
    candidates(core, now, wake_only).into_iter().map(|(at, _)| at).min()
}

fn check_at(core: &Core, id: &str, config: &Value, history: &Value, now: i64, future: Option<i64>) -> i64 {
    let scheduled = core.scheduler.background.next_check.get(id).copied().unwrap_or(now);
    let due = due_codex_keys_for(config, true, history, now);
    if due.is_empty() && !enabled(config, "onReset") {
        return future.unwrap_or(i64::MAX);
    }
    if scheduled <= now || due.is_empty() {
        return scheduled.min(future.unwrap_or(i64::MAX));
    }
    let scanned_at = history["lastStartedAt"].as_i64().unwrap_or(0);
    let newest_due = due.iter().filter_map(|key| key.split_once(':'))
        .filter_map(|(kind, timestamp)| match kind {
            "reset" | "weekly" => timestamp.parse::<i64>().ok(),
            _ => None,
        }).max().unwrap_or(0);
    let overdue_daily = enabled(config, "daily") && config["times"].as_array().into_iter().flatten()
        .filter_map(|clock| local_slot(now, clock.as_str()?))
        .any(|slot| slot > scanned_at && slot <= now && now - slot <= 3600000);
    if newest_due > scanned_at || overdue_daily { now } else { scheduled }
}

impl Background {
    fn force_refresh(&mut self) {
        self.last_poll.retain(|id, _| self.running.as_ref() == Some(id));
    }
}

pub(crate) fn refresh_saved(core: &mut Core) {
    core.scheduler.background.force_refresh();
    tick_background(core, now_ms());
    arm(core);
}

pub(super) fn tick_background(core: &mut Core, now: i64) {
    if let Some((_, id)) = candidates(core, now, false).into_iter().filter(|(at, _)| *at <= now).min() {
        let config = preferences(core, &id);
        let task_due = active(&config) && {
            let history = record_const(core, "codex", &id);
            check_at(core, &id, &config, &history, now, next_task(&config, &history, now)) <= now
        };
        start_background(core, id, false, !task_due);
    }
}

pub fn snapshot_for(core: &Core, id: &str) -> Value {
    if native_id(core) == Some(id) && core.scheduler.background.running.as_deref() != Some(id) {
        return super::snapshot(core)["codex"].clone();
    }
    let history = record(core, "codex", id);
    let background = &core.scheduler.background;
    let working = background.running.as_deref() == Some(id);
    let support = background.support.get(id).cloned().unwrap_or_default();
    let message = background.messages.get(id).cloned().unwrap_or_else(|| {
        if history["outcome"] == "error" || history["outcome"] == "uncertain" {
            safe_message(history["errorCode"].as_str().unwrap_or("ACTION_FAILED"))
        } else { String::new() }
    });
    json!({
        "checking": working && !background.sending,
        "running": working && background.sending,
        "paused": !scheduler_enabled(core, "codex"),
        "windowSupported": support["supported"],
        "windowDurationMinutes": support["durationMinutes"],
        "windowMessage": support["message"],
        "outcome": history["outcome"],
        "message": message,
        "previousWarmupCompletedAt": history["previousWarmupCompletedAt"],
        "warmupCompletedAt": history["warmupCompletedAt"],
        "nextQuotaRecoveryAt": history["nextQuotaRecoveryAt"],
    })
}

pub(super) fn publish_accounts(core: &Core, window: &crate::desktop::WebviewWindow) {
    if let Ok(catalog) = codex_accounts::saved_accounts(core.store.codex_accounts_path()) {
        for id in catalog.as_array().into_iter().flatten().filter_map(|row| row["id"].as_str()) {
            let _ = window.emit("meternest-account-automation-updated", &json!({"id":id, "state":snapshot_for(core, id)}));
        }
    }
}

pub fn run_for(core: &mut Core, id: String) -> Result<(), AppError> {
    if !scheduler_enabled(core, "codex") {
        return Err(action_error("SOURCE_HIDDEN"));
    }
    if native_busy(core) || core.scheduler.background.running.is_some() {
        return Err(AppError::message("Codex 正在执行任务，请稍后再试。"));
    }
    if native_id(core) == Some(&id) {
        scan_target(core, "codex", true, Some(id));
    } else {
        start_background(core, id, true, false);
    }
    Ok(())
}

fn start_background(core: &mut Core, id: String, manual: bool, poll_only: bool) {
    core.scheduler.background.running = Some(id.clone());
    core.scheduler.background.sending = false;
    let interval = core.prefs()["refreshMinutes"]["codex"].as_i64().unwrap_or(1).saturating_mul(60_000);
    let now = now_ms();
    core.scheduler.background.last_poll.insert(id.clone(), now);
    if !poll_only {
        core.scheduler.background.next_check.insert(id.clone(), now.saturating_add(interval));
    }
    let path = core.store.codex_accounts_path();
    let proxy = core.proxy_url();
    let handle = core.handle.clone();
    if !poll_only { publish(core); }
    handle.clone().spawn_task(async move {
        let result: Result<_, AppError> = async {
            let mut profile = AutomationProfile::open(path, &id).await?;
            let quota = profile.quota(&proxy).await?;
            Ok((profile, quota))
        }.await;
        handle.post_job(Box::new(move |core| {
            if poll_only {
                if !core.scheduler.disposed && scheduler_enabled(core, "codex")
                    && native_id(core) != Some(&id) && core.proxy_url() == proxy
                    && core.scheduler.background.last_poll.contains_key(&id)
                {
                    if let Ok((_, quota)) = result {
                        if quota["status"] == "ready" {
                            codex_accounts::quota::remember_and_publish(core, &id, &quota, now_ms());
                        }
                    }
                }
                core.scheduler.background.running = None;
                arm(core);
                return;
            }
            match result {
                Ok((profile, quota)) => after_quota(core, id, manual, profile, quota, proxy),
                Err(error) => {
                    let diagnostic = error.quota_diagnostic.clone()
                        .unwrap_or_else(|| codex_accounts::quota::failure_result(&error));
                    quota_failed(core, &id, manual, error, diagnostic, now);
                }
            }
        }));
    });
}

const MAX_QUOTA_ATTEMPTS: u8 = 3;

fn read_attempts(history: &Value) -> HashMap<String, u8> {
    serde_json::from_value(history["backgroundAttempts"].clone()).unwrap_or_default()
}

fn note_quota_failure(attempts: &mut HashMap<String, u8>, due: &[String]) -> bool {
    attempts.retain(|key, _| due.contains(key));
    let mut exhausted = false;
    for key in due {
        let count = attempts.entry(key.clone()).or_default();
        if *count < MAX_QUOTA_ATTEMPTS {
            *count += 1;
            exhausted |= *count == MAX_QUOTA_ATTEMPTS;
        }
    }
    exhausted
}

fn quota_failed(core: &mut Core, id: &str, manual: bool, error: AppError, diagnostic: Value, started_at: i64) {
    let config = preferences(core, id);
    let mut history = record(core, "codex", id);
    let due = due_codex_keys_for(&config, true, &history, started_at);
    let check = if manual { "manual" } else if due.is_empty() { "poll" } else { "scheduled" };
    codex_accounts::quota::log_failure(&mut core.store, Some(id), check, diagnostic);
    let mut report = manual;
    if !manual && scheduler_enabled(core, "codex") && active(&config) && !due.is_empty() {
        let mut attempts = read_attempts(&history);
        report = note_quota_failure(&mut attempts, &due);
        // Keep the normal refresh interval between attempts at the same deadline.
        history["lastStartedAt"] = json!(started_at);
        history["backgroundAttempts"] = json!(attempts);
        if let Err(error) = save(core, "codex", id, history) {
            eprintln!("MeterNest: {error}");
            report = false;
        }
    }
    let result = report.then(|| ("error", quota_failure_message(&error.code, manual)));
    finish(core, id, manual, result, Some(error), now_ms());
}

fn after_quota(core: &mut Core, id: String, manual: bool, profile: AutomationProfile, quota: Value, proxy: String) {
    let now = now_ms();
    if core.scheduler.disposed || !scheduler_enabled(core, "codex") || native_id(core) == Some(&id) {
        finish(core, &id, manual, None, None, now);
        return;
    }
    if !manual && (super::super::system_wake::waiting_for_scheduled_resume(core)
        || super::super::system_wake::settling_deadline(core, now).is_some()) {
        core.scheduler.background.next_check.remove(&id);
        finish(core, &id, manual, None, None, now);
        return;
    }
    let config = preferences(core, &id);
    let window = window_of(&quota);
    let weekly = weekly_window_of(&quota);
    if let Some(support) = window_support(&quota) {
        core.scheduler.background.support.insert(id.clone(), support);
    }
    if quota["status"] != "ready" {
        let code = if quota["status"] == "unavailable" { "CODEX_QUOTA_UNAVAILABLE" } else { "AUTH_REQUIRED" };
        quota_failed(core, &id, manual, action_error(code), codex_accounts::quota::unavailable_result(&quota), now);
        return;
    }
    codex_accounts::quota::remember_and_publish(core, &id, &quota, now);
    let mut history = record(core, "codex", &id);
    let previous_keys = history["keys"].clone();
    apply_observed_windows(&mut history, window.as_ref(), weekly.as_ref(), now, false);
    let keys = if manual {
        manual_codex_keys(&history, window.as_ref(), weekly.as_ref(), now)
    } else {
        due_codex_keys_for(&config, window.is_some() || weekly.is_some(), &history, now)
    };
    if !manual && quota_trigger_time(&keys, now).is_some_and(|deadline| {
        quota["quotaSample"]["startedAt"].as_i64().is_none_or(|sample| sample < deadline)
    }) {
        // The polling read crossed the deadline. Verify the new window with a fresh read.
        core.scheduler.background.next_check.remove(&id);
        finish(core, &id, manual, None, None, now);
        return;
    }
    history["lastStartedAt"] = json!(now);
    let mut attempts = read_attempts(&history);
    if !manual {
        attempts.retain(|key, count| keys.contains(key) && *count >= MAX_QUOTA_ATTEMPTS);
        history["backgroundAttempts"] = json!(attempts);
        if history["outcome"] == "error" && attempts.is_empty() {
            core.scheduler.background.messages.remove(&id);
            history["outcome"] = json!(if history["warmupCompletedAt"].as_i64().unwrap_or(0) > 0 { "sent" } else { "idle" });
            history["errorCode"] = json!("");
        }
    }
    let keys: Vec<_> = keys.into_iter().filter(|key| {
        manual || attempts.get(key).copied().unwrap_or(0) < MAX_QUOTA_ATTEMPTS
    }).collect();
    let exhausted = [window.as_ref(), weekly.as_ref()].into_iter().flatten().any(|quota| {
        quota["end"].as_i64().is_some_and(|end| end > now)
            && quota["used"].as_f64().is_some_and(|used| used >= 100.0)
    });
    let already_done = completed_warmup_history(history.clone(), window.as_ref(), weekly.as_ref(), &keys, now).is_some();
    if keys.is_empty() || already_done || exhausted || !matches!(codex_warmup_decision(&quota, window.as_ref(), &keys, manual, now), Ok(CodexWarmupDecision::Send)) {
        // Keep an unready trigger available for the next fresh quota read.
        if already_done { reserve_codex_keys(&mut history, &keys); }
        if let Err(error) = save(core, "codex", &id, history) {
            finish(core, &id, manual, Some(("error", safe_message(&error.code))), Some(error), now);
            return;
        }
        let outcome = manual.then(|| if already_done { ("skipped", "当前窗口已完成预热".into()) }
            else { ("skipped", CODEX_WARMUP_SKIPPED.into()) });
        finish(core, &id, manual, outcome, None, now);
        return;
    }
    reserve_codex_keys(&mut history, &keys);
    if let Err(error) = save(core, "codex", &id, history) {
        finish(core, &id, manual, Some(("error", safe_message(&error.code))), Some(error), now);
        return;
    }
    core.scheduler.background.sending = true;
    publish(core);
    let handle = core.handle.clone();
    handle.clone().spawn_task(async move {
        let mut profile = profile;
        let sent = crate::automations::codex_client::warmup_at(&id, Some(&proxy), Some(&profile)).await;
        let completed = now_ms();
        let after = if sent.is_ok() { profile.quota(&proxy).await.ok() } else { None };
        drop(profile);
        handle.post_job(Box::new(move |core| {
            match sent {
                Ok(_) => {
                    if let Some(quota) = after.filter(|quota| quota["status"] == "ready") {
                        codex_accounts::quota::remember_and_publish(core, &id, &quota, now_ms());
                        let mut history = record(core, "codex", &id);
                        apply_observed_windows(&mut history, window_of(&quota).as_ref(), weekly_window_of(&quota).as_ref(), now_ms(), false);
                        let _ = save(core, "codex", &id, history);
                    }
                    finish(core, &id, manual, Some(("sent", "预热请求已完成".into())), None, completed);
                }
                Err(error) => {
                    if error.code != "CODEX_UNCERTAIN" {
                        let mut history = record(core, "codex", &id);
                        history["keys"] = previous_keys;
                        if !manual {
                            let mut attempts = read_attempts(&history);
                            for key in keys {
                                attempts.insert(key, MAX_QUOTA_ATTEMPTS);
                            }
                            history["backgroundAttempts"] = json!(attempts);
                        }
                        let _ = save(core, "codex", &id, history);
                    }
                    let outcome = if error.code == "CODEX_UNCERTAIN" { "uncertain" } else { "error" };
                    finish(core, &id, manual, Some((outcome, safe_message(&error.code))), Some(error), now_ms());
                }
            }
        }));
    });
}

fn finish(core: &mut Core, id: &str, manual: bool, result: Option<(&str, String)>, error: Option<AppError>, at: i64) {
    if let Some((outcome, message)) = result {
        let mut history = record(core, "codex", id);
        if outcome == "sent" {
            let next = history["nextQuotaRecoveryAt"].as_i64();
            rotate_warmup_times(&mut history, at, next);
            history["warmupAt"] = json!(at);
            history["lastSuccessfulWarmupAt"] = json!(at);
        }
        history["outcome"] = json!(outcome);
        history["errorCode"] = json!(error.map(|error| normalize_code(&error.code)).unwrap_or_default());
        history["lastAt"] = json!(at);
        history["lastStartedAt"] = json!(at);
        history["trigger"] = json!(if manual { "manual" } else { "auto" });
        let message = match save(core, "codex", id, history) {
            Ok(()) => message,
            Err(error) => safe_message(&error.code),
        };
        core.scheduler.background.messages.insert(id.into(), message.clone());
        notify_codex_account(core, id, manual, message);
    }
    core.scheduler.background.running = None;
    core.scheduler.background.sending = false;
    publish(core);
    arm(core);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_refresh_is_independent_of_automation_and_never_wakes() {
        let next = |task, last, online, wake| next_background_check(task, last, 120_000, 1000, 0, online, wake);
        assert_eq!(next(None, None, true, false), Some(1000));
        assert_eq!(next(None, Some(500), true, false), Some(120_500));
        assert_eq!(next(None, None, true, true), None);
        assert_eq!(next(None, None, false, false), None);
        assert_eq!(next(Some(2000), Some(500), true, false), Some(2000));
        assert_eq!(next(Some(2000), None, true, true), Some(2000));
    }

    #[test]
    fn manual_refresh_keeps_inflight_account_and_expires_other_polls() {
        let mut background = Background::default();
        background.running = Some("a".into());
        background.last_poll.insert("a".into(), 100);
        background.last_poll.insert("b".into(), 200);
        background.force_refresh();
        assert_eq!(background.last_poll.get("a"), Some(&100));
        assert!(!background.last_poll.contains_key("b"));
    }

    #[test]
    fn polling_is_silent_and_each_due_task_reports_once_after_retries() {
        let mut attempts = HashMap::new();
        assert!(!note_quota_failure(&mut attempts, &[]));
        let due = ["weekly:first".into()];
        assert!(!note_quota_failure(&mut attempts, &due));
        assert!(!note_quota_failure(&mut attempts, &due));
        assert!(note_quota_failure(&mut attempts, &due));
        assert!(!note_quota_failure(&mut attempts, &due));
        let next = ["weekly:next".into()];
        assert!(!note_quota_failure(&mut attempts, &next));
        assert!(!attempts.contains_key(&due[0]));
    }

    #[test]
    fn legacy_preferences_follow_the_first_verified_native_account_once() {
        let legacy = json!({"onReset":true,"daily":true,"times":["09:30"],"notify":true,"wake":true});
        let mut prefs = json!({"automation":{"codex":legacy,"workbuddy":{"daily":true}}});
        let mut entries = Map::new();
        assert!(migrate_preferences(&mut prefs, &mut entries, "personal"));
        assert!(!migrate_preferences(&mut prefs, &mut entries, "team"));
        assert_eq!(entries["personal"], legacy);
        assert!(entries.get("team").is_none());
        assert_eq!(prefs["automation"]["workbuddy"]["daily"], true);
    }

    #[test]
    fn distinct_accounts_keep_separate_window_deadlines_and_processed_keys() {
        let config = json!({"daily":false,"onReset":true});
        let now = 1_800_000_000_000_i64;
        let personal = json!({"windowEnd":now-1000,"weeklyWindowEnd":now+60_000,"keys":[format!("reset:{}",now-1000)]});
        let team = json!({"windowEnd":now+4000,"weeklyWindowEnd":now-1000,"keys":[]});
        assert_eq!(next_task(&config, &personal, now), Some(now+60_000));
        assert_eq!(next_task(&config, &team, now), Some(now+4000));
        assert!(due_codex_keys_for(&config, true, &personal, now).is_empty());
        assert_eq!(due_codex_keys_for(&config, true, &team, now), vec![format!("weekly:{}",now-1000)]);
    }
}
