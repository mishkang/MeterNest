use crate::error::AppError;
use crate::util::{http_client, now_ms, sha256_hex};
use reqwest::{Client, RequestBuilder};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

const ORIGIN: &str = "https://copilot.tencent.com";
const DOMAIN: &str = "copilot.tencent.com";

#[derive(Serialize, Deserialize)]
pub(super) struct Session {
    access: String,
    refresh: String,
    expires: i64,
    domain: String,
    pub uid: String,
    pub workspace: String,
}

fn invalid() -> AppError {
    super::failure("NETWORK_ERROR")
}

fn expired() -> AppError {
    AppError::new("AUTH_EXPIRED", "WorkBuddy 授权已失效，请重新登录。")
}

pub(super) fn account_id(uid: &str, workspace: &str) -> String {
    sha256_hex(&serde_json::to_vec(&(uid, workspace)).unwrap_or_default())
}

fn client() -> Result<Client, AppError> {
    http_client("", Duration::from_secs(12)).map_err(|_| invalid())
}

async fn request(builder: RequestBuilder) -> Result<Value, AppError> {
    let mut response = builder
        .header("Accept", "application/json")
        .header("User-Agent", "WorkBuddy/5.12.3")
        .send()
        .await
        .map_err(|_| invalid())?;
    if matches!(response.status().as_u16(), 401 | 403) {
        return Err(expired());
    }
    if !response.status().is_success() {
        return Err(invalid());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| invalid())? {
        if body.len() + chunk.len() > 2 * 1024 * 1024 {
            return Err(invalid());
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|_| invalid())
}

fn code(value: &Value) -> Option<i64> {
    value["code"]
        .as_i64()
        .or_else(|| value["code"].as_str()?.parse().ok())
}

fn data(value: Value) -> Result<Value, AppError> {
    if code(&value) != Some(0) {
        return Err(invalid());
    }
    Ok(value["data"].clone())
}

fn identifier(value: &Value) -> String {
    value
        .as_str()
        .map(str::to_owned)
        .or_else(|| value.as_u64().map(|n| n.to_string()))
        .unwrap_or_default()
}

impl Session {
    fn install_token(&mut self, token: &Value) -> Result<(), AppError> {
        self.access = token["accessToken"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(invalid)?
            .into();
        if let Some(refresh) = token["refreshToken"].as_str().filter(|s| !s.is_empty()) {
            self.refresh = refresh.into();
        }
        if let Some(domain) = token["domain"].as_str().filter(|s| !s.is_empty()) {
            self.domain = domain.into();
        }
        self.expires = token["expiresAt"]
            .as_i64()
            .filter(|n| *n > 0)
            .or_else(|| {
                token["expiresIn"]
                    .as_i64()
                    .filter(|n| *n > 0)
                    .map(|n| now_ms().saturating_add(n.saturating_mul(1000)))
            })
            .unwrap_or(0);
        Ok(())
    }

    fn endpoint(&self) -> String {
        let domain = self.domain.trim().to_ascii_lowercase();
        if matches!(
            domain.as_str(),
            "tencent.sso.copilot.tencent.com" | "tencent.sso.codebuddy.cn"
        ) {
            return ORIGIN.into();
        }
        let cloud_host = [
            ".sso.copilot.tencent.com",
            ".copilot.qq.com",
            ".sso.codebuddy.cn",
        ]
        .into_iter()
        .any(|suffix| {
            domain.strip_suffix(suffix).is_some_and(|label| {
                !label.is_empty()
                    && label
                        .bytes()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            })
        });
        if cloud_host {
            format!("https://{domain}")
        } else {
            ORIGIN.into()
        }
    }

    fn workspace_headers(&self, mut builder: RequestBuilder) -> RequestBuilder {
        if !self.workspace.is_empty() {
            builder = builder
                .header("X-Enterprise-Id", &self.workspace)
                .header("X-Tenant-Id", &self.workspace);
        }
        builder.header("X-Domain", &self.domain)
    }

    fn meter(&self, client: &Client, path: &str, body: &Value) -> RequestBuilder {
        self.workspace_headers(client.post(format!("{}{path}", self.endpoint())))
            .bearer_auth(&self.access)
            .header("X-User-Id", &self.uid)
            .header("X-Product", "SaaS")
            .header("X-IDE-Type", "WorkBuddy")
            .json(body)
    }
}

pub(super) async fn begin() -> Result<(String, String), AppError> {
    let state = data(
        request(
            client()?
                .post(format!("{ORIGIN}/v2/plugin/auth/state"))
                .query(&[("platform", "workbuddy")])
                .json(&json!({}))
                .header("X-No-Authorization", "true")
                .header("X-No-User-Id", "true")
                .header("X-No-Enterprise-Id", "true")
                .header("X-No-Department-Info", "true"),
        )
        .await?,
    )?;
    let state_id = state["state"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 4096)
        .ok_or_else(invalid)?;
    let mut page =
        url::Url::parse(state["authUrl"].as_str().unwrap_or("")).map_err(|_| invalid())?;
    if page.scheme() != "https"
        || page.port().is_some()
        || !page.username().is_empty()
        || page.password().is_some()
        || !matches!(
            page.host_str(),
            Some(
                "www.workbuddy.cn"
                    | "workbuddy.cn"
                    | "copilot.tencent.com"
                    | "www.codebuddy.cn"
                    | "codebuddy.cn"
            )
        )
    {
        return Err(AppError::message("WorkBuddy 返回了无法识别的授权页面。"));
    }
    page.query_pairs_mut()
        .append_pair("version", "5.12.3")
        .append_pair(
            "loginSessionId",
            &format!("{:032x}", rand::random::<u128>()),
        );
    Ok((state_id.to_owned(), page.to_string()))
}

pub(super) async fn poll(
    state: &str,
    mut cancel: tokio::sync::watch::Receiver<bool>,
) -> Result<(Session, String), AppError> {
    let run = async {
        let client = client()?;
        let token = loop {
            let value = request(
                client
                    .get(format!("{ORIGIN}/v2/plugin/auth/token"))
                    .query(&[("state", state)]),
            )
            .await?;
            match code(&value) {
                Some(11217) => {}
                Some(0) if value["data"]["accessToken"].is_string() => break value["data"].clone(),
                Some(0) => {}
                _ => return Err(invalid()),
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        };
        let mut session = Session {
            access: String::new(),
            refresh: String::new(),
            expires: 0,
            domain: DOMAIN.into(),
            uid: String::new(),
            workspace: String::new(),
        };
        session.install_token(&token)?;
        let who = loop {
            let value = request(
                client
                    .get(format!("{ORIGIN}/v2/plugin/login/account"))
                    .query(&[("state", state)])
                    .bearer_auth(&session.access)
                    .header("X-Domain", &session.domain)
                    .header("X-No-User-Id", "true")
                    .header("X-No-Enterprise-Id", "true"),
            )
            .await?;
            match code(&value) {
                Some(12151) => {}
                Some(0) if !identifier(&value["data"]["uid"]).is_empty() => {
                    break value["data"].clone()
                }
                Some(0) => {}
                _ => return Err(invalid()),
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        };
        session.uid = identifier(&who["uid"]);
        session.workspace = identifier(&who["enterpriseId"]);
        if session.workspace.is_empty()
            && who["type"]
                .as_str()
                .is_some_and(|value| !value.is_empty() && value != "personal")
        {
            return Err(AppError::message("无法确认 WorkBuddy 工作区，请重新授权。"));
        }
        let name = ["nickname", "nickName", "name"]
            .iter()
            .find_map(|key| who[*key].as_str().filter(|s| !s.trim().is_empty()))
            .unwrap_or("WorkBuddy");
        let workspace = who["enterpriseName"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("");
        let name = if workspace.is_empty() {
            name.into()
        } else {
            format!("{name} · {workspace}")
        };
        Ok((session, name))
    };
    tokio::select! {
        _ = cancel.wait_for(|value| *value) => Err(AppError::new("CANCELLED", "已取消 WorkBuddy 登录。")),
        result = tokio::time::timeout(Duration::from_secs(300), run) => result.map_err(|_| AppError::message("WorkBuddy 授权已超时，请重试。"))?,
    }
}

pub(super) async fn query(
    id: String,
    name: String,
    claim: bool,
    details: bool,
) -> Result<(Value, Option<Value>), AppError> {
    let mut session = super::accounts::read_session(id.clone()).await?;
    let client = client()?;
    if session.expires > 0 && session.expires <= now_ms() + 60_000 {
        if session.refresh.is_empty() {
            return Err(expired());
        }
        let response = request(
            session
                .workspace_headers(client.post(format!(
                    "{}/v2/plugin/auth/token/refresh",
                    session.endpoint()
                )))
                .header("X-Refresh-Token", &session.refresh)
                .header("X-Auth-Refresh-Source", "plugin")
                .json(&json!({})),
        )
        .await?;
        session.install_token(&data(response)?)?;
        super::accounts::save_session(id.clone(), &session).await?;
    }
    let session = std::sync::Arc::new(session);
    let request_meter = move |path: &str, body: Value| {
        let builder = session.meter(&client, path, &body);
        Box::pin(request(builder)) as futures::future::BoxFuture<'static, Result<Value, AppError>>
    };
    let mut summary = request_meter(super::data::SUMMARY_PATH, json!({})).await?;
    if code(&summary) == Some(0) {
        summary["code"] = json!(0);
    }
    let mut points = super::data::normalize_summary(&summary, &name)?;
    let checkin = if claim {
        Some(match super::query::check_in(&request_meter, false).await {
            Ok((outcome, credit, _)) => json!({"outcome":outcome,"credit":credit}),
            Err(error) => json!({"outcome":"error","message":error.message}),
        })
    } else {
        None
    };
    if details {
        if let Ok(more) = super::data::fetch_credit_data(request_meter, summary).await {
            if let (Some(points), Some(more)) = (points.as_object_mut(), more.as_object()) {
                points.extend(more.clone());
            }
        }
    }
    Ok((points, checkin))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspaces_have_separate_account_identifiers() {
        assert_ne!(account_id("one", "team"), account_id("one", ""));
        assert_ne!(account_id("a:b", "c"), account_id("a", "b:c"));
    }

    #[test]
    fn only_known_enterprise_hosts_can_receive_credentials() {
        let mut session = Session {
            access: String::new(),
            refresh: String::new(),
            expires: 0,
            uid: "one".into(),
            workspace: "team".into(),
            domain: "demo.sso.copilot.tencent.com".into(),
        };
        assert_eq!(session.endpoint(), "https://demo.sso.copilot.tencent.com");
        session.domain = "user.example.com".into();
        assert_eq!(session.endpoint(), ORIGIN);
        session.domain = "tencent.sso.copilot.tencent.com".into();
        assert_eq!(session.endpoint(), ORIGIN);
    }
}
