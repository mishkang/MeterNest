use crate::{
    locale,
    monitor::{data, feed, local_client},
    util,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    io,
    path::PathBuf,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Preferences {
    pub language: String,
    pub show_feed: bool,
    pub show_value: bool,
    pub tray_only_at_login: bool,
    pub use_proxy: bool,
    pub proxy: String,
    pub codex_minutes: u32,
    pub feed_minutes: u32,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            language: "system".into(),
            show_feed: true,
            show_value: true,
            tray_only_at_login: false,
            use_proxy: false,
            proxy: String::new(),
            codex_minutes: 1,
            feed_minutes: 10,
        }
    }
}

fn config() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("meternest"))
}
fn cache() -> Option<PathBuf> {
    Some(dirs::cache_dir()?.join("meternest/feed.json"))
}
fn config_file() -> Option<PathBuf> {
    Some(config()?.join("preferences.json"))
}
fn startup_file() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("autostart/meternest.desktop"))
}

fn write(path: Option<PathBuf>, bytes: &[u8]) -> io::Result<()> {
    let path = path.ok_or_else(|| io::Error::other("Missing XDG directory"))?;
    std::fs::create_dir_all(path.parent().expect("file has parent"))?;
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, bytes)?;
    std::fs::rename(temporary, path)
}

impl Preferences {
    pub fn read() -> Self {
        config_file()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default()
    }

    pub fn proxy(&self) -> &str {
        if self.use_proxy {
            &self.proxy
        } else {
            ""
        }
    }

    pub fn minutes(&self) -> Value {
        json!({"codex":self.codex_minutes, "feed":self.feed_minutes})
    }

    pub fn wire(&self) -> Value {
        json!({
            "enabledProviders":{"codex":true, "workbuddy":false}, "language":self.language,
            "showResetFeed":self.show_feed, "showWorkBuddyHistory":false,
            "showTrayValue":self.show_value, "trayValueSource":"codex",
            "startupSupported":startup_supported(),
            "openAtLogin":self.tray_only_at_login && startup_file().is_some_and(|p| p.is_file()),
            "networkMode":if self.use_proxy {"proxy"} else {"direct"}, "proxyUrl":self.proxy,
            "refreshMinutes":self.minutes(), "version":option_env!("METERNEST_VERSION").unwrap_or(env!("CARGO_PKG_VERSION")), "initialPage":"general",
            "locale":locale::payload(locale::resolve(&self.language)),
        })
    }

    pub fn save(request: &Value, previous: &Self) -> Result<Self, &'static str> {
        let minutes = |name: &str| {
            request["refreshMinutes"][name]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| *n > 0)
                .ok_or("刷新间隔必须是不小于 1 的正整数（分钟）")
        };
        let language = request["language"]
            .as_str()
            .filter(|value| locale::preference_is_valid(value))
            .ok_or("操作未完成，请重试")?;
        let use_proxy = request["networkMode"] == "proxy";
        let proxy = request["proxyUrl"].as_str().unwrap_or("").trim();
        if proxy.len() > 2048 {
            return Err("代理地址过长");
        }
        if use_proxy
            && !url::Url::parse(proxy).is_ok_and(|url| {
                matches!(
                    url.scheme(),
                    "http" | "https" | "socks5" | "socks5h" | "socks4" | "socks4a"
                ) && url.host().is_some()
                    && url.path().trim_matches('/').is_empty()
                    && url.query().is_none()
                    && url.fragment().is_none()
            })
        {
            return Err("请输入完整代理地址，例如 http://127.0.0.1:7897");
        }
        let next = Self {
            language: language.into(),
            show_feed: request["showResetFeed"] == true,
            show_value: request["showTrayValue"] == true,
            use_proxy,
            proxy: proxy.into(),
            tray_only_at_login: request["openAtLogin"] == true && startup_supported(),
            codex_minutes: minutes("codex")?,
            feed_minutes: minutes("feed")?,
        };
        if previous.tray_only_at_login != next.tray_only_at_login
            || (next.tray_only_at_login && !startup_file().is_some_and(|p| p.is_file()))
        {
            startup(next.tray_only_at_login).map_err(|_| "操作未完成，请重试")?;
        }
        if write(
            config_file(),
            &serde_json::to_vec(&next).expect("preferences are serializable"),
        )
        .is_err()
        {
            if previous.tray_only_at_login != next.tray_only_at_login {
                let _ = startup(previous.tray_only_at_login);
            }
            return Err("操作未完成，请重试");
        }
        Ok(next)
    }
}

fn startup_supported() -> bool {
    std::env::current_exe().is_ok_and(|path| path == std::path::Path::new("/usr/bin/meternest"))
}

fn startup(enabled: bool) -> io::Result<()> {
    if enabled {
        return write(startup_file(), b"[Desktop Entry]\nType=Application\nName=MeterNest\nExec=/usr/bin/meternest --tray-only\n");
    }
    if let Some(path) = startup_file() {
        match std::fs::remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub enum Source {
    Codex,
    Feed,
}

pub struct ResultEvent {
    source: Source,
    generation: u64,
    result: Result<Value, crate::error::AppError>,
}

pub struct Monitor {
    pub state: Value,
    pub prefs: Preferences,
    generation: u64,
    codex_due: Instant,
    feed_due: Instant,
    feed_failures: usize,
    codex_failures: usize,
}

impl Monitor {
    pub fn new(delay: Duration) -> Self {
        let cached = cache()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .and_then(|value| data::decode_feed_cache(value, util::now_ms()));
        let (records, updated) = cached.unzip();
        let prefs = Preferences::read();
        let due = Instant::now() + delay;
        Self {
            state: json!({"enabledProviders":{"codex":true,"workbuddy":false},
            "showResetFeed":prefs.show_feed, "showWorkBuddyHistory":false, "provider":"codex",
            "account":null, "records":records.unwrap_or_default(), "feedUpdatedAt":updated,
            "accountError":"", "sources":[], "loading":false, "accountLoading": false, "feedLoading": false,
            "refreshMinutes":prefs.minutes()}),
            prefs,
            generation: 0,
            codex_due: due,
            feed_due: due,
            feed_failures: 0,
            codex_failures: 0,
        }
    }

    pub fn apply(&mut self, next: Preferences) {
        let network_changed = self.prefs.proxy() != next.proxy();
        if network_changed || self.prefs.show_feed != next.show_feed {
            self.generation = self.generation.wrapping_add(1);
            self.codex_due = Instant::now();
            self.feed_due = self.codex_due;
            for key in ["accountLoading", "feedLoading", "loading"] {
                self.state[key] = false.into();
            }
            self.state["sources"] = json!([]);
            self.feed_failures = 0;
            self.codex_failures = 0;
        } else {
            let now = Instant::now();
            if self.prefs.codex_minutes != next.codex_minutes {
                self.codex_due = now + interval(next.codex_minutes);
            }
            if self.prefs.feed_minutes != next.feed_minutes {
                self.feed_due = now + interval(next.feed_minutes);
            }
        }
        self.state["showResetFeed"] = next.show_feed.into();
        self.state["refreshMinutes"] = next.minutes();
        self.prefs = next;
    }

    pub fn schedule(
        &mut self,
        source: Source,
        force: bool,
        rt: &tokio::runtime::Runtime,
        sender: &std::sync::mpsc::Sender<crate::Event>,
    ) -> bool {
        let (due, loading) = match source {
            Source::Codex => (self.codex_due, "accountLoading"),
            Source::Feed if self.prefs.show_feed => (self.feed_due, "feedLoading"),
            Source::Feed => return false,
        };
        if self.state[loading] == true || !force && Instant::now() < due {
            return false;
        }
        self.state[loading] = true.into();
        self.state["loading"] = true.into();
        let generation = self.generation;
        let proxy = self.prefs.proxy().to_owned();
        let sender = sender.clone();
        rt.spawn(async move {
            let result = match source {
                Source::Codex => local_client::read_codex_with_account(&proxy)
                    .await
                    .map(|(value, _)| value),
                Source::Feed => feed::fetch_source(&data::SOURCES[0], &proxy)
                    .await
                    .map(|records| Value::Array(data::merge_records(vec![records]))),
            };
            let _ = sender.send(crate::Event::Result(ResultEvent {
                source,
                generation,
                result,
            }));
        });
        true
    }

    pub fn complete(&mut self, event: ResultEvent) -> bool {
        if event.generation != self.generation {
            return false;
        }
        let now = Instant::now();
        let stamp = util::to_iso(util::now_ms());
        match event.source {
            Source::Codex => {
                self.state["accountLoading"] = false.into();
                self.codex_due = now + interval(self.prefs.codex_minutes);
                match event.result {
                    Ok(account) => {
                        self.codex_failures = 0;
                        self.state["accountError"] = "".into();
                        self.state["account"] = account;
                        self.state["updatedAt"] = stamp.into();
                    }
                    Err(error) => {
                        let transient = matches!(
                            error.code.as_str(),
                            "CODEX_TIMEOUT"
                                | "CODEX_CONNECTION"
                                | "CODEX_EXITED"
                                | "CODEX_REQUEST_FAILED"
                        );
                        if let Some(delay) = feed::retry_delay(&mut self.codex_failures, transient)
                        {
                            self.codex_due = now + Duration::from_millis(delay as u64);
                        }
                        // A failing request cannot establish that the last account is still signed in.
                        self.state["account"] = Value::Null;
                        self.state["accountError"] =
                            local_client::codex_failure_message(&error).into();
                    }
                }
            }
            Source::Feed => {
                self.state["feedLoading"] = false.into();
                self.feed_due = now + interval(self.prefs.feed_minutes);
                match event.result {
                    Ok(records) => {
                        self.feed_failures = 0;
                        self.state["sources"] = json!([]);
                        self.state["feedUpdatedAt"] = stamp.clone().into();
                        if let Some(records) = records.as_array() {
                            let _ = write(
                                cache(),
                                data::encode_feed_cache(records, &stamp)
                                    .to_string()
                                    .as_bytes(),
                            );
                        }
                        self.state["records"] = records;
                    }
                    Err(error) => {
                        if let Some(delay) =
                            feed::retry_delay(&mut self.feed_failures, feed::is_retryable(&error))
                        {
                            self.feed_due = now + Duration::from_millis(delay as u64);
                        } else {
                            self.state["sources"] = json!([{"name":data::SOURCES[0].name,"ok":false,"error":data::feed_error(&error)}]);
                        }
                    }
                }
            }
        }
        self.state["loading"] =
            json!(self.state["feedLoading"] == true || self.state["accountLoading"] == true);
        true
    }

    pub fn tray_label(&self) -> String {
        if !self.prefs.show_value {
            return String::new();
        }
        let bucket = self.state["account"]["buckets"]
            .as_array()
            .and_then(|buckets| {
                buckets
                    .iter()
                    .find(|bucket| bucket["id"] == "codex")
                    .or_else(|| buckets.first())
            });
        bucket
            .and_then(|bucket| {
                ["primary", "secondary"]
                    .into_iter()
                    .find_map(|key| bucket[key]["remainingPercent"].as_f64())
            })
            .map(|percent| format!("{percent:.0}%"))
            .unwrap_or_else(|| "—".into())
    }
}

fn interval(minutes: u32) -> Duration {
    Duration::from_secs(u64::from(minutes.max(1)) * 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_reads_both_quota_shapes_and_respects_preference() {
        let mut monitor = Monitor::new(Duration::ZERO);
        monitor.prefs.show_value = true;
        monitor.state["account"]["buckets"] = json!([
            {"id":"extra", "primary":{"remainingPercent":100}},
            {"id":"codex", "primary":{"remainingPercent":64.0}, "secondary":{"remainingPercent":23.0}}
        ]);
        assert_eq!(monitor.tray_label(), "64%");
        monitor.state["account"]["buckets"][1]["primary"] = Value::Null;
        assert_eq!(monitor.tray_label(), "23%");
        monitor.state["account"] = Value::Null;
        assert_eq!(monitor.tray_label(), "—");
        monitor.prefs.show_value = false;
        assert!(monitor.tray_label().is_empty());
    }

    #[test]
    fn changing_network_rejects_previous_results() {
        let mut monitor = Monitor::new(Duration::ZERO);
        let generation = monitor.generation;
        let mut next = monitor.prefs.clone();
        next.use_proxy = !next.use_proxy;
        next.proxy = "http://127.0.0.1:7890".into();
        if !next.use_proxy {
            monitor.prefs.proxy = next.proxy.clone();
        }
        monitor.apply(next);
        assert!(!monitor.complete(ResultEvent {
            source: Source::Codex,
            generation,
            result: Ok(json!({"identity":"old@example.com"})),
        }));
    }
}
