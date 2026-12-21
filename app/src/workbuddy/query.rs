use super::data::{fetch_credit_data, normalize_summary, SUMMARY_PATH};
use super::{failure, message, WorkBuddyResult};
use crate::error::AppError;
use futures::future::BoxFuture;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio::sync::Mutex;
use tokio::time::{timeout, Duration};

const STATUS_PATH: &str = "/v2/billing/meter/checkin-activity-status";
const CLAIM_PATH: &str = "/v2/billing/meter/daily-checkin";
const MAX_FRAME: u64 = 4 * 1024 * 1024 + 256 * 1024;

pub struct Transport {
    _process: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}
impl Transport {
    pub fn new(mut process: Child) -> Result<Self, AppError> {
        let unsupported = || failure("UNSUPPORTED_RUNTIME");
        let input = process.stdin.take().ok_or_else(unsupported)?;
        let output = BufReader::new(process.stdout.take().ok_or_else(unsupported)?);
        Ok(Self {
            _process: process,
            input,
            output,
        })
    }

    async fn send(&mut self, body: Value, limit: u64) -> Result<Value, AppError> {
        let unsupported = || failure("UNSUPPORTED_RUNTIME");
        let mut bytes = serde_json::to_vec(&body).map_err(|_| unsupported())?;
        bytes.push(b'\n');
        if bytes.len() > 524_288 {
            return Err(unsupported());
        }
        self.input
            .write_all(&bytes)
            .await
            .map_err(|_| unsupported())?;
        let mut output = Vec::new();
        (&mut self.output)
            .take(limit + 1)
            .read_until(b'\n', &mut output)
            .await
            .map_err(|_| unsupported())?;
        if output.last() != Some(&b'\n') || output.len() as u64 > limit {
            return Err(unsupported());
        }
        let frame: Value = serde_json::from_slice(&output).map_err(|_| unsupported())?;
        if frame["ok"] == true {
            return Ok(frame["data"].clone());
        }
        let code = frame["code"].as_str().unwrap_or("");
        Err(if message(code).is_some() {
            failure(code)
        } else {
            unsupported()
        })
    }
}

pub(super) type Request<'a> =
    dyn Fn(&str, Value) -> BoxFuture<'static, Result<Value, AppError>> + Send + Sync + 'a;

pub async fn run_query(
    mut transport: Transport,
    payload: Value,
    kind: &str,
) -> Result<WorkBuddyResult, AppError> {
    let timeout_ms = if kind == "credits" { 300_000 } else { 12_000 };
    timeout(Duration::from_millis(timeout_ms), async move {
        let info = transport.send(payload, 128 * 1024).await?;
        let account_key = info["accountKey"]
            .as_str()
            .filter(|key| {
                key.len() == 64
                    && key
                        .bytes()
                        .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            })
            .ok_or_else(|| failure("UNSUPPORTED_RUNTIME"))?
            .to_owned();
        if kind == "identity" {
            return Ok(WorkBuddyResult::Identity { account_key });
        }
        let shared = Arc::new(Mutex::new(transport));
        let request = {
            let shared = Arc::clone(&shared);
            move |route: &str, body: Value| -> BoxFuture<'static, Result<Value, AppError>> {
                let shared = Arc::clone(&shared);
                let command = json!({"action":"request","route":route,"body":body});
                Box::pin(async move { shared.lock().await.send(command, MAX_FRAME).await })
            }
        };
        let result = match kind {
            "models" => {
                let response = request("/v3/config", json!({})).await?;
                let mut models = meternest_model_rules::normalize(&response["data"])
                    .filter(|models| !models.is_empty())
                    .ok_or_else(|| failure("NETWORK_ERROR"))?;
                attach_icons(&mut models, &shared).await;
                WorkBuddyResult::Models(
                    models
                        .into_iter()
                        .map(|model| serde_json::to_value(model).unwrap())
                        .collect(),
                )
            }
            "checkin" | "checkin-status" => {
                let (outcome, credit, streak) =
                    check_in(&request, kind == "checkin-status").await?;
                WorkBuddyResult::Checkin {
                    account_key,
                    outcome: outcome.to_string(),
                    credit,
                    streak,
                }
            }
            "credits" | "summary" => {
                let raw = request(SUMMARY_PATH, json!({})).await?;
                let mut account = normalize_summary(&raw, info["identity"].as_str().unwrap_or(""))
                    .map_err(|_| failure("NETWORK_ERROR"))?;
                if kind == "credits" {
                    let details = fetch_credit_data(request.clone(), raw).await?;
                    if let (Some(account), Some(details)) =
                        (account.as_object_mut(), details.as_object())
                    {
                        account.extend(details.clone());
                    }
                }
                WorkBuddyResult::Credits(account)
            }
            _ => return Err(failure("UNSUPPORTED_RUNTIME")),
        };
        shared
            .lock()
            .await
            .send(json!({"action":"verify"}), 1024)
            .await?;
        Ok(result)
    })
    .await
    .map_err(|_| failure("QUERY_TIMEOUT"))?
}

async fn attach_icons(models: &mut [meternest_model_rules::Model], shared: &Arc<Mutex<Transport>>) {
    let mut missing = models
        .iter_mut()
        .filter(|model| !model.icon_url.starts_with("data:"))
        .collect::<Vec<_>>();
    if missing.is_empty() {
        return;
    }
    // Limit each response even if many models fall back to client SVGs.
    for chunk in missing.chunks_mut(32) {
        let items: Vec<_> = chunk
            .iter()
            .map(|model| json!({"id":model.id,"name":model.name,"hasIcon":!model.icon_url.is_empty()}))
            .collect();
        if let Ok(value) = shared
            .lock()
            .await
            .send(json!({"action":"icons","items":items}), MAX_FRAME)
            .await
        {
            if let Some(icons) = value.as_array() {
                for (model, icon) in chunk.iter_mut().zip(icons) {
                    if let Some(url) = icon["iconUrl"].as_str() {
                        let local = meternest_model_rules::icon_url(url);
                        if local.is_empty() { continue; }
                        model.icon_url = local;
                        model.icon_template = icon["iconTemplate"] == true;
                    }
                }
            }
        }
    }
}

type Checkin = (&'static str, Option<f64>, Option<f64>);
fn code(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.parse().ok())
        .or_else(|| {
            if value.is_null() || value.as_str() == Some("") {
                Some(0.0)
            } else {
                value.as_bool().map(|flag| if flag { 1.0 } else { 0.0 })
            }
        })
}
fn credit(value: Option<&Value>) -> Option<f64> {
    code(value?).filter(|num| num.is_finite() && *num >= 0.0)
}
fn unpack(value: &Value) -> Result<Result<&Value, &'static str>, AppError> {
    match value.get("code").and_then(code) {
        Some(1001.0) => Ok(Err("done")),
        Some(1002.0) => Ok(Err("ineligible")),
        Some(1003.0) => Ok(Err("inactive")),
        Some(0.0) | None
            if value.is_object()
                && (value.get("code").is_none()
                    || value.get("code").and_then(code) == Some(0.0)) =>
        {
            Ok(Ok(value
                .get("data")
                .filter(|data| data.is_object())
                .unwrap_or(value)))
        }
        _ => Err(failure("NETWORK_ERROR")),
    }
}
pub(super) async fn check_in(request: &Request<'_>, status_only: bool) -> Result<Checkin, AppError> {
    let result = async {
        let raw = request(STATUS_PATH, json!({})).await?;
        let status = match unpack(&raw)? {
            Ok(status) => status,
            Err(outcome) => return Ok((outcome, None, None)),
        };
        if status["active"] == false {
            return Ok(("inactive", None, None));
        }
        let today = &status["today_checked_in"];
        if status["active"] != true
            || !(today.is_boolean()
                || today.is_number() && matches!(today.as_f64(), Some(0.0 | 1.0)))
        {
            return Err(failure("NETWORK_ERROR"));
        }
        if today == true || today.as_f64() == Some(1.0) {
            return Ok((
                "done",
                Some(credit(status.get("today_credit")).unwrap_or(0.0)),
                Some(credit(status.get("streak_days")).unwrap_or(0.0)),
            ));
        }
        if status_only {
            return Ok(("pending", None, None));
        }
        let raw = request(CLAIM_PATH, json!({})).await?;
        let reward = match unpack(&raw)? {
            Ok(reward) => reward,
            Err(outcome) => return Ok((outcome, None, None)),
        };
        let points = credit(reward.get("credit")).ok_or_else(|| failure("NETWORK_ERROR"))?;
        Ok((
            "claimed",
            Some(points),
            Some(credit(reward.get("streak_days")).unwrap_or(0.0)),
        ))
    }
    .await;
    if let Err(error) = &result {
        // Some vendor clients can read the account but require their own app for claims.
        if error.code == "AUTH_EXPIRED"
            && request(SUMMARY_PATH, json!({}))
                .await
                .is_ok_and(|value| unpack(&value).is_ok())
        {
            return Ok(("own-app", None, None));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    #[tokio::test]
    async fn polls_before_claiming_and_skips_repeated_claims() {
        let claimed = AtomicUsize::new(0);
        let request = |route: &str, _| -> BoxFuture<'static, Result<Value, AppError>> {
            let value = if route == STATUS_PATH {
                json!({"code":0,"data":{"active":true,"today_checked_in":true,"today_credit":100}})
            } else {
                claimed.fetch_add(1, Ordering::SeqCst);
                json!({})
            };
            Box::pin(async move { Ok(value) })
        };
        assert_eq!(
            check_in(&request, false).await.unwrap(),
            ("done", Some(100.0), Some(0.0))
        );
        assert_eq!(claimed.load(Ordering::SeqCst), 0);
    }
}
