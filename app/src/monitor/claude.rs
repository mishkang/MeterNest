use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Value};
use std::{io, path::PathBuf, process::Stdio, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

pub const FEED_URL: &str = "https://airesetalert.com/claude-code/";
const FEED_ORIGIN: &str = "https://airesetalert.com";
const REQUEST_ID: &str = "meternest-quota";

fn window(key: &str, usage: &Value, field: &str) -> Option<Value> {
    let percent = usage[field].as_f64()?;
    if !(0.0..=100.0).contains(&percent) {
        return None;
    }
    let resets_at = usage["resets_at"]
        .as_i64()
        .or_else(|| crate::util::parse_time(usage["resets_at"].as_str()?).map(|ms| ms / 1000));
    Some(json!({"key":key,"remainingPercent":(100.0-percent).round() as u8,"resetsAt":resets_at}))
}

fn windows(usage: &Value) -> Vec<Value> {
    let mut result: Vec<_> = [
        ("five_hour", &usage["five_hour"]),
        ("seven_day", &usage["seven_day"]),
    ]
    .into_iter()
    .filter_map(|(key, item)| {
        window(key, item, "utilization").or_else(|| window(key, item, "used_percentage"))
    })
    .collect();
    let is_fable = |name: &Value| {
        name.as_str().is_some_and(|s| {
            s.split(|c: char| !c.is_ascii_alphanumeric())
                .any(|word| word.eq_ignore_ascii_case("fable"))
        })
    };
    let live = usage["model_scoped"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| is_fable(&entry["display_name"]))
        .find_map(|entry| window("fable", entry, "utilization"));
    let cached = || {
        usage["limits"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|entry| {
                entry["kind"] == "weekly_scoped"
                    && is_fable(&entry["scope"]["model"]["display_name"])
            })
            .find_map(|entry| window("fable", entry, "percent"))
    };
    result.extend(live.or_else(cached));
    result
}

fn config(home: &std::path::Path) -> Value {
    let path = home.join(".claude.json");
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn cache_identity(config: &Value) -> Option<&str> {
    config["oauthAccount"]["accountUuid"]
        .as_str()
        .or(config["oauthAccount"]["emailAddress"].as_str())
        .filter(|identity| !identity.is_empty())
}

fn account(config: &Value, usage: &Value, at: i64) -> Option<Value> {
    let windows = windows(usage);
    if windows.is_empty() {
        return None;
    }
    let login = &config["oauthAccount"];
    let identity = login["emailAddress"].as_str().unwrap_or("");
    Some(
        json!({"identity":identity,"windows":windows,"updatedAt":crate::util::to_iso(at),
        "plan":login["subscriptionType"].as_str().unwrap_or("")}),
    )
}

fn binary(home: &std::path::Path) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    [
        home.join(".local/bin/claude"),
        home.join(".claude/local/claude"),
        "/opt/homebrew/bin/claude".into(),
        "/usr/local/bin/claude".into(),
    ]
    .into_iter()
    .chain(
        std::env::var_os("PATH")
            .iter()
            .flat_map(std::env::split_paths)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join("claude")),
    )
    .find(|path| {
        path.metadata()
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    })
}

async fn query(binary: PathBuf, home: &std::path::Path) -> io::Result<Value> {
    let user = std::env::var_os("USER")
        .or_else(|| home.file_name().map(ToOwned::to_owned))
        .unwrap_or_default();
    let mut tool_path = vec![
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ];
    if let Some(parent) = binary.parent() {
        tool_path.insert(0, parent.to_owned());
    }
    if let Some(inherited) = std::env::var_os("PATH") {
        tool_path.extend(std::env::split_paths(&inherited));
    }
    let path = std::env::join_paths(tool_path).map_err(io::Error::other)?;
    let mut command = tokio::process::Command::new(binary);
    command
        .args([
            "--print",
            "--verbose",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--strict-mcp-config",
            "--setting-sources",
            "",
        ])
        .current_dir(home)
        .env("USER", user)
        .env("PATH", path)
        .env_remove("ANTHROPIC_AUTH_TOKEN")
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("ANTHROPIC_BASE_URL")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = command.spawn()?;
    let mut input = child.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?;
    let mut output = BufReader::new(child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?);
    let mut request = json!({"type":"control_request","request_id":REQUEST_ID,
        "request":{"subtype":"get_usage","skip_behaviors":true}})
    .to_string();
    request.push('\n');
    input.write_all(request.as_bytes()).await?;
    drop(input);
    let mut line = String::new();
    while output.read_line(&mut line).await? != 0 {
        if let Ok(message) = serde_json::from_str::<Value>(&line) {
            if message["type"] == "control_response"
                && message["response"]["request_id"] == REQUEST_ID
            {
                return Ok(message["response"]["response"]["rate_limits"].clone());
            }
        }
        line.clear();
    }
    Ok(Value::Null)
}

pub async fn fetch_account(force: bool) -> Result<Value, &'static str> {
    let Some(home) = dirs::home_dir() else {
        return Err("暂未读取到 Claude Code 额度，请确认本机已安装并登录 Claude Code。");
    };
    let before = config(&home);
    let now = crate::util::now_ms();
    let cached = |config: &Value, max_age| {
        let cache = &config["cachedUsageUtilization"];
        let at = cache["fetchedAtMs"]
            .as_i64()
            .or_else(|| cache["fetchedAtMs"].as_f64().map(|n| n as i64))?;
        (0..=max_age)
            .contains(&now.saturating_sub(at))
            .then(|| account(config, &cache["utilization"], at))
            .flatten()
    };
    if !force && cache_identity(&before).is_some() {
        if let Some(value) = cached(&before, 60_000) {
            return Ok(value);
        }
    }
    let executable = binary(&home);
    if let Some(executable) = executable.as_ref() {
        let result = tokio::time::timeout(Duration::from_secs(12), query(executable.clone(), &home)).await;
        let after = config(&home);
        if cache_identity(&before) != cache_identity(&after) {
            return Err("暂未读取到 Claude Code 额度，请确认本机已安装并登录 Claude Code。");
        }
        if let Ok(Ok(usage)) = result {
            let at = after["cachedUsageUtilization"]["fetchedAtMs"]
                .as_f64()
                .map(|ms| ms as i64)
                .unwrap_or_else(crate::util::now_ms);
            if let Some(value) = account(&after, &usage, at) {
                return Ok(value);
            }
        }
    }
    cache_identity(&before)
        .and_then(|_| cached(&before, 3_600_000))
        .ok_or(if executable.is_none() {
            "未找到 Claude Code 命令行工具（claude）。"
        } else {
            "暂未读取到 Claude Code 额度，请确认本机已安装并登录 Claude Code。"
        })
}

static ROW: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(?s)<a class="reset-row" href="(/reset/[a-z0-9-]+/)"[^>]*>(.*?)</a>"#).unwrap()
});
static TIME: Lazy<Regex> = Lazy::new(|| Regex::new(r#"datetime="([^"]+)""#).unwrap());
static COPY: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r#"(?s)<span class="reset-row-main"[^>]*><strong>(.*?)</strong><small>(.*?)</small>"#,
    )
    .unwrap()
});
static HERO_STAGE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
    r#"(?s)<section class="reset-hero[^"]*"[^>]*>.*?<span class="hero-badge">([^<]+)</span>.*?<a class="hero-link" href="(/reset/[a-z0-9-]+/)""#
).unwrap()
});
static TAG: Lazy<Regex> = Lazy::new(|| Regex::new(r"<[^>]+>").unwrap());

fn clean(input: &str) -> String {
    TAG.replace_all(input, "")
        .trim()
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn parse_feed(html: &str) -> Vec<Value> {
    let hero_stage = HERO_STAGE.captures(html);
    let mut seen = std::collections::HashSet::new();
    let mut records: Vec<_> = ROW.captures_iter(html).filter_map(|row| {
        let path = row.get(1)?.as_str();
        let body = row.get(2)?.as_str();
        let at = TIME.captures(body)?.get(1)?.as_str();
        let time = crate::util::parse_time(at)?;
        let copy = COPY.captures(body)?;
        let title = clean(copy.get(1)?.as_str());
        let summary = clean(copy.get(2)?.as_str());
        let kind = summary.split('·').next().unwrap_or_default().trim();
        let title = if matches!(kind, "重置卡发放" | "额度重置") && !title.starts_with(kind) {
            format!("{kind} · {title}")
        } else { title };
        if title.is_empty() || !seen.insert(path) {
            return None;
        }
        let header_stage = hero_stage.as_ref().filter(|hero| &hero[2] == path).map(|hero| hero[1].trim());
        let (stage, label) = if body.contains("stage-done") || body.contains(">已完成<") || header_stage == Some("已完成") {
            ("completed", "已完成")
        } else if body.contains(">预告<") || header_stage == Some("预告") {
            ("announced", "预告")
        } else if let Some(label) = header_stage {
            ("", label)
        } else {
            ("", "")
        };
        Some((time, json!({"id":path,"title":title,"summary":summary,"link":format!("{FEED_ORIGIN}{path}"),
            "updatedAt":crate::util::to_iso(time),"stage":stage,"stageLabel":label,
            "posts":[{"translation":summary,"at":crate::util::to_iso(time),"role":if stage=="completed" {"complete"} else {"update"}}]})))
    }).collect();
    records.sort_by_key(|(time, _)| std::cmp::Reverse(*time));
    records.into_iter().map(|(_, record)| record).collect()
}

pub async fn fetch_feed(proxy: &str) -> Option<Vec<Value>> {
    let client = crate::util::http_client(proxy, Duration::from_secs(10)).ok()?;
    let response = client
        .get(FEED_URL)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    let records = parse_feed(&response.text().await.ok()?);
    (!records.is_empty()).then_some(records)
}

static DETAIL_PATH: Lazy<Regex> = Lazy::new(|| Regex::new(r"^/reset/[a-z0-9-]+/$").unwrap());
static DETAIL: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(?s)<article class="reset-detail[^"]*"[^>]*>(.*?)</article>"#).unwrap()
});
static TITLE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?s)<h1[^>]*>(.*?)</h1>").unwrap());
static SUMMARY: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(?s)<p class="detail-summary"[^>]*>(.*?)</p>"#).unwrap());
static STAGE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(?s)<span class="stage-tag[^"]*"[^>]*>(.*?)</span>"#).unwrap());
static FACTS: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?s)<dt>(.*?)</dt><dd>(.*?)</dd>").unwrap());
static SOURCE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(?s)<a class="pill source-pill"[^>]*>.*?<span>([^<]+)</span></a>"#).unwrap()
});

fn parse_detail(html: &str) -> Option<Value> {
    let article = DETAIL.captures(html)?.get(1)?.as_str();
    let title = clean(TITLE.captures(article)?.get(1)?.as_str());
    let summary = clean(SUMMARY.captures(article)?.get(1)?.as_str());
    if title.is_empty() || summary.is_empty() {
        return None;
    }
    let stage = STAGE
        .captures(article)
        .and_then(|m| m.get(1))
        .map(|m| clean(m.as_str()));
    let facts: Vec<_> = FACTS
        .captures_iter(article)
        .map(|m| {
            let value = m[2].replace("<small>", " · ");
            json!({"label":clean(&m[1]),"value":clean(&value)})
        })
        .collect();
    let sources: Vec<_> = SOURCE
        .captures_iter(article)
        .map(|m| clean(&m[1]))
        .collect();
    Some(
        json!({"title":title,"summary":summary,"stageLabel":stage,"facts":facts,"sources":sources}),
    )
}

pub async fn fetch_detail(path: &str, proxy: &str) -> Option<Value> {
    if !DETAIL_PATH.is_match(path) {
        return None;
    }
    let client = crate::util::http_client(proxy, Duration::from_secs(10)).ok()?;
    let response = client
        .get(format!("{FEED_ORIGIN}{path}"))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    parse_detail(&response.text().await.ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fable_only_appears_for_an_explicit_model_window() {
        let mut usage = json!({"seven_day":{"utilization":38},"five_hour":null});
        assert_eq!(windows(&usage).len(), 1);
        usage["limits"] = json!([
            {"kind":"weekly_scoped","scope":{"model":{"display_name":"Fable"}},"percent":71,"resets_at":"2026-12-13T00:43:00Z"},
            {"kind":"weekly_scoped","scope":{"model":{"display_name":"Sonnet"}},"percent":9}
        ]);
        assert_eq!(
            windows(&usage)[1],
            json!({"key":"fable","remainingPercent":29,"resetsAt":1797122580})
        );
    }

    #[test]
    fn parses_full_article_without_copying_navigation() {
        let html = r#"<article class="reset-detail tone-done"><span class="stage-tag stage-done">已完成</span><h1>测试记录</h1>
            <p class="detail-summary">到 Settings &gt; Usage 查看，到期前有效。</p>
            <dt>到账时间</dt><dd>05:59<small>美西 13:59</small></dd>
            <a class="pill source-pill" href="https://x.com/example"><span>@Example on X</span></a>
            <nav>较早一轮</nav></article>"#;
        let detail = parse_detail(html).unwrap();
        assert_eq!(detail["summary"], "到 Settings > Usage 查看，到期前有效。");
        assert_eq!(detail["facts"][0]["value"], "05:59 · 美西 13:59");
        assert_eq!(detail["sources"][0], "@Example on X");
        assert!(parse_detail("<p>记录不存在</p>").is_none());
    }

    #[test]
    fn parses_public_history_and_keeps_site_links() {
        let html = r#"<a class="reset-row" href="/reset/claude-sample/"><time datetime="2026-11-10T21:59:58Z"></time>
            <span class="reset-row-main" title="sample"><strong>额度重置</strong><small>Pro &amp; Max</small></span></a>"#;
        let records = parse_feed(html);
        assert_eq!(records[0]["summary"], "Pro & Max");
        assert_eq!(
            records[0]["link"],
            "https://airesetalert.com/reset/claude-sample/"
        );
    }
}
