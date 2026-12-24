use super::*;
use crate::automations::action_error;

type ReadResult = Result<(Value, Option<local_client::CodexSession>), AppError>;
type Reply = Box<dyn FnOnce(&mut Core, Result<Value, AppError>) + Send>;

struct Request {
    panel_windows: bool,
    account: Option<String>,
    since: Option<i64>,
    reply: Reply,
}

pub(super) struct Flight {
    epoch: u64,
    proxy: String,
    started_at: i64,
    requests: Vec<Request>,
    deferred: Vec<Request>,
}

pub(crate) fn check(
    core: &mut Core,
    account: String,
    since: i64,
    reply: impl FnOnce(&mut Core, Result<Value, AppError>) + Send + 'static,
) {
    enqueue(core, Request { panel_windows: false, account: Some(account), since: Some(since), reply: Box::new(reply) });
}

// Reuse the verification read. Only the current session may supply a panel
// snapshot; the saved-account worker must never replace the local account.
pub(crate) fn after_warmup(
    core: &mut Core,
    id: String,
    reply: impl FnOnce(&mut Core, Result<Value, AppError>) + Send + 'static,
) {
    check(core, id.clone(), now_ms(), move |core, read| {
        if read.as_ref().is_ok_and(|account| account["status"] == "unavailable") {
            // Display only. Never use a prior reading to confirm this warm-up.
            core.monitor.startup_codex_quota = core.monitor.codex_quota_session.as_ref()
                .filter(|session| session.account_key == id)
                .and_then(|session| {
                    let (previous, at) = crate::codex_accounts::quota::startup_view(&core.store, &id)?;
                    Some((session.clone(), previous, at))
                });
        }
        // complete() pushes the updated panel snapshot after this callback.
        reply(core, read);
    });
}

pub(crate) fn list_pending(core: &Core) -> bool {
    core.monitor.codex_flight.is_some() || !core.monitor.subscription_requests.is_empty()
}

pub(super) fn refresh_windows(core: &mut Core) {
    enqueue(core, Request {
        panel_windows: true, account: None, since: None, reply: Box::new(|_, _| {}),
    });
}

pub(super) fn refresh(core: &mut Core) {
    if core.monitor.codex_flight.as_ref().is_some_and(|flight| {
        flight.epoch == epoch_of(core, "codex") && flight.proxy == core.proxy_url()
            && flight.requests.iter().any(|request| request.account.is_none())
    }) {
        return;
    }
    enqueue(core, Request { panel_windows: false, account: None, since: None, reply: Box::new(|_, _| {}) });
}

fn fresh_sample(account: &Value, since: i64) -> bool {
    account["quotaSample"]["startedAt"].as_i64().is_some_and(|at| at >= since)
}

fn enqueue(core: &mut Core, request: Request) {
    let proxy = core.proxy_url();
    let epoch = epoch_of(core, "codex");
    if !valid_request(core, "codex", epoch) || core.codex_switching {
        (request.reply)(core, Err(action_error("SESSION_CHANGED")));
        return;
    }
    // Always join an in-flight refresh first. Its result may already meet the deadline.
    if let Some(flight) = core.monitor.codex_flight.as_mut() {
        if flight.epoch == epoch && flight.proxy == proxy {
            flight.requests.push(request);
        } else {
            flight.deferred.push(request);
        }
        return;
    }
    if request.since.is_some_and(|since| fresh_sample(&core.monitor.state["account"], since))
        && core.monitor.state["accountError"] == ""
        && core.monitor.state["account"]["status"] == "ready"
        && core.monitor.codex_sample_proxy.as_deref() == Some(proxy.as_str())
        && core.monitor.codex_quota_session.as_ref().is_some_and(|session| {
            request.account.as_deref() == Some(session.account_key.as_str())
        })
    {
        let cached = core.monitor.state["account"].clone();
        (request.reply)(core, Ok(cached));
        return;
    }
    core.monitor.codex_flight = Some(Flight {
        epoch, proxy: proxy.clone(), started_at: now_ms(), requests: vec![request], deferred: Vec::new(),
    });
    core.monitor.state["accountLoading"] = json!(true);
    let handle = core.handle.clone();
    handle.clone().spawn_task(async move {
        let result = read_with_retry(&proxy).await;
        handle.post_job(Box::new(move |core| complete(core, result)));
    });
}

fn complete(core: &mut Core, result: ReadResult) {
    let Some(flight) = core.monitor.codex_flight.take() else { return };
    let valid = valid_request(core, "codex", flight.epoch) && !core.codex_switching
        && core.proxy_url() == flight.proxy;
    // Requests queued after a settings change belong to the new connection.
    let mut refresh_after_change = false;
    let mut followups = flight.deferred;
    core.monitor.state["accountLoading"] = json!(false);
    if valid {
        let manual = flight.requests.iter().any(|r| r.panel_windows);
        let shared = flight.requests.iter().any(|r| !r.panel_windows);
        apply_result(core, &result, flight.proxy, manual, shared);
    }
    for request in flight.requests {
        if !valid {
            refresh_after_change |= request.account.is_none();
            (request.reply)(core, Err(action_error("SESSION_CHANGED")));
            continue;
        }
        if let Some(result) = result_for(&request, &result, flight.started_at) {
            (request.reply)(core, result);
        } else {
            followups.push(request);
        }
    }
    for request in followups {
        enqueue(core, request);
    }
    if refresh_after_change && !core.codex_switching {
        refresh_provider(core, "codex", false);
    }
    publish(core);
    schedule_refresh(core);
}

fn result_for(request: &Request, result: &ReadResult, flight_started_at: i64) -> Option<Result<Value, AppError>> {
    match result {
        Ok((_, session)) if request.account.as_ref().is_some_and(|id| {
            session.as_ref().is_none_or(|session| &session.account_key != id)
        }) => Some(Err(action_error("SESSION_CHANGED"))),
        Ok((quota, _)) if request.since.is_some_and(|since| !fresh_sample(quota, since)) => None,
        Ok((quota, _)) => Some(Ok(quota.clone())),
        Err(error) if request.account.as_ref().zip(error.account_identity.as_ref()).is_some_and(|(id, actual)| id != actual) => {
            Some(Err(action_error("SESSION_CHANGED")))
        }
        Err(_) if request.since.is_some_and(|since| flight_started_at < since) => None,
        Err(error) => Some(Err(error.clone())),
    }
}

// Release the shared read between retries so other accounts can proceed.
// Only retry the read. The scheduler still decides whether a warm-up is due.
fn refresh_delay(error: Option<&AppError>, retries: &mut usize, interval: i64) -> i64 {
    if error.is_some_and(transient_account_read) {
        if let Some(delay) = [1_000, 5_000, 15_000].get(*retries) {
            *retries += 1;
            return interval.min(*delay);
        }
    } else {
        *retries = 0;
    }
    if error.is_some_and(|e| e.code == "SESSION_CHANGED") { 1_000 } else { interval }
}

fn apply_result(core: &mut Core, result: &ReadResult, proxy: String, manual: bool, shared: bool) {
    let sampled_at = now_ms();
    let retry = result.as_ref().err().is_some_and(|error| error.code == "SESSION_CHANGED");
    let interval = interval_of(core, "codex");
    let delay = refresh_delay(result.as_ref().err(), &mut core.monitor.account_read_retries, interval);
    core.monitor.last_refresh_at.insert("codex".into(), Some(sampled_at));
    core.monitor.next_refresh_at.insert("codex".into(), Some(sampled_at.saturating_add(delay)));
    match result {
        Ok((account, session)) => {
            core.monitor.startup_codex_quota = None;
            if account["status"] == "unavailable" {
                let id = session.as_ref().map(|session| session.account_key.as_str());
                crate::codex_accounts::quota::log_failure(
                    &mut core.store, id, "poll", crate::codex_accounts::quota::unavailable_result(account),
                );
            }
            let mut view = account.clone();
            if manual && !shared && session.is_some() && session == &core.monitor.codex_quota_session
                && account["status"] == "ready" && core.monitor.state["account"]["status"] == "ready"
            {
                for key in ["identity", "plan", "resetCredits"] {
                    view[key] = core.monitor.state["account"][key].clone();
                }
            }
            core.monitor.codex_quota_session = session.clone()
                .filter(|_| matches!(account["status"].as_str(), Some("ready" | "unavailable")));
            core.monitor.codex_sample_proxy = Some(proxy);
            core.monitor.state["account"] = view;
            core.monitor.state["accountError"] = json!("");
            core.monitor.state["updatedAt"] = json!(to_iso(sampled_at));
            if let Some(session) = &core.monitor.codex_quota_session {
                let id = session.account_key.clone();
                let ready = (account["status"] == "ready").then_some(account);
                if shared {
                    crate::automations::scheduler::accounts::record_native_sample(core, &id, ready, sampled_at);
                }
                if ready.is_some() && !shared {
                    crate::codex_accounts::quota::publish_windows(core, &id, account, sampled_at);
                }
            }
        }
        Err(error) => {
            crate::codex_accounts::quota::log_failure(
                &mut core.store, error.account_identity.as_deref(), "poll",
                crate::codex_accounts::quota::failure_result(error),
            );
            if let Some(id) = error.account_identity.as_deref().filter(|_| shared && !retry) {
                crate::automations::scheduler::accounts::record_native_sample(core, id, None, sampled_at);
            }
            let cached = core.monitor.can_keep_codex_quota(error);
            if !cached {
                let preview = core.monitor.startup_codex_quota.take().filter(|(session, _, _)| {
                    retain_codex_cache(error) && error.account_identity.as_deref() == Some(session.account_key.as_str())
                });
                core.monitor.clear_codex_quota();
                core.monitor.startup_codex_quota = preview;
            }
            let message = local_client::codex_failure_message(error);
            core.monitor.state["accountError"] = json!(if cached || core.monitor.startup_codex_quota.is_some() {
                format!("{message} 显示上次成功结果，当前额度尚未确认。")
            } else { message });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_read_internal_error_retries_are_bounded_and_identity_scoped() {
        let mut e = AppError::with_status("CODEX_REQUEST_FAILED", "", 1);
        e.quota_diagnostic = Some(json!({"rpcCode":-32603,"messageCategory":"other"}));
        let mut count = 0;
        assert!(!retain_codex_cache(&e));
        e.account_identity = Some("current".into());
        assert!(retain_codex_cache(&e));
        for expected in [1000, 5000, 15000, 120000, 120000] {
            assert_eq!(refresh_delay(Some(&e), &mut count, 120000), expected);
        }
        assert_eq!(refresh_delay(None, &mut count, 120000), 120000);
        assert_eq!(count, 0);
        for category in ["authentication", "rate_limit"] {
            e.quota_diagnostic = Some(json!({"rpcCode":-32603,"messageCategory":category}));
            assert!(!retain_codex_cache(&e));
            assert_eq!(refresh_delay(Some(&e), &mut count, 120000), 120000);
        }
    }

    #[test]
    fn sample_started_before_deadline_is_not_used_for_the_due_task() {
        assert!(!fresh_sample(&json!({"quotaSample":{"startedAt":99,"completedAt":101}}), 100));
        assert!(fresh_sample(&json!({"quotaSample":{"startedAt":100,"completedAt":101}}), 100));
        assert!(!fresh_sample(&Value::Null, 100));
    }

    #[test]
    fn refresh_and_warmup_share_a_fresh_read_and_reject_other_accounts() {
        let refresh = Request { panel_windows: false, account: None, since: None, reply: Box::new(|_, _| {}) };
        let warmup = Request { panel_windows: false, account: Some("second".into()), since: Some(100), reply: Box::new(|_, _| {}) };
        let session = local_client::CodexSession { account_key: "second".into(), revision: "revision".into() };
        let quota = |started_at| json!({"quotaSample":{"startedAt":started_at,"completedAt":101}});
        let prior = Ok((quota(99), Some(session.clone())));
        assert_eq!(result_for(&refresh, &prior, 99).unwrap().unwrap(), quota(99));
        assert!(result_for(&warmup, &prior, 99).is_none());

        let current = Ok((quota(100), Some(session)));
        assert_eq!(result_for(&refresh, &current, 100).unwrap().unwrap(),
                   result_for(&warmup, &current, 100).unwrap().unwrap());
        let wrong_account = Ok((quota(100), Some(local_client::CodexSession {
            account_key: "first".into(), revision: "revision".into(),
        })));
        assert_eq!(result_for(&warmup, &wrong_account, 100).unwrap().unwrap_err().code, "SESSION_CHANGED");

        let failed = Err(action_error("NETWORK_ERROR"));
        assert!(result_for(&warmup, &failed, 99).is_none());
        assert_eq!(result_for(&warmup, &failed, 100).unwrap().unwrap_err().code, "NETWORK_ERROR");
    }

}
