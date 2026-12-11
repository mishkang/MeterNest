use crate::dom::*;
use crate::i18n::{self, credits, tr};
use crate::models;
use js_sys::Date;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::HashSet;
use wasm_bindgen::{closure::Closure, JsCast, JsValue};
use wasm_bindgen_futures::spawn_local;
use web_sys::Node;

const PAGE_SIZE: usize = 3;
const WINDOW_HEIGHT: f64 = 530.0;
const MODEL_TOOLTIP_DELAY_MS: i32 = 350;
type PendingTooltip = (i32, Closure<dyn FnMut()>);

struct Panel {
    state: Value,
    provider: String,
    period: String,
    credit_pages: [usize; 2],
    record_page: usize,
    revision: u64,
    record_id: Option<String>,
    public_details: std::collections::HashMap<String, Value>,
    public_detail_pending: HashSet<String>,
    public_detail_errors: HashSet<String>,
    old_scroll: i32,
    expanded: HashSet<String>,
    model_fingerprint: String,
    fit_frame: Option<i32>,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            state: Value::Null,
            provider: "codex".into(),
            period: "valid".into(),
            credit_pages: [1; 2],
            record_page: 1,
            revision: 0,
            record_id: None,
            public_details: Default::default(),
            public_detail_pending: HashSet::new(),
            public_detail_errors: HashSet::new(),
            old_scroll: 0,
            expanded: HashSet::new(),
            model_fingerprint: String::new(),
            fit_frame: None,
        }
    }
}

thread_local! { static PANEL: RefCell<Panel> = RefCell::new(Panel::default()); }
thread_local! { static PENDING_TOOLTIP: RefCell<Option<PendingTooltip>> = const { RefCell::new(None) }; }

fn enabled(state: &Value, provider: &str) -> bool {
    option_on(&state["enabledProviders"][provider])
}
fn records(state: &Value) -> &[Value] {
    seq(&state["records"])
}
fn ov() -> El {
    query("main")
}
fn date(value: &Value, compact: bool) -> String {
    let time = value
        .as_f64()
        .map_or_else(|| parse_date(value), |seconds| seconds * 1000.0);
    let mut options = vec![
        ("timeZone", "Asia/Shanghai"),
        ("month", "2-digit"),
        ("day", "2-digit"),
        ("hour", "2-digit"),
        ("minute", "2-digit"),
        ("hourCycle", "h23"),
    ];
    if !compact {
        options.extend([("year", "numeric"), ("second", "2-digit")]);
    }
    i18n::date_format(time, &options)
}

pub(crate) fn duration(value: &Value) -> String {
    let m = number(value);
    if m == 0.0 {
        return tr!("额度窗口");
    }
    for (divisor, label) in [
        (10080.0, "{0}周额度"),
        (1440.0, "{0} 天额度"),
        (60.0, "{0}小时额度"),
    ] {
        if m % divisor == 0.0 {
            return tr!(label, m / divisor);
        }
    }
    tr!("{0} 分钟额度", m)
}

fn remaining(value: &Value) -> String {
    let seconds = number(value);
    if seconds <= 0.0 {
        return String::new();
    }
    let minutes = ((seconds * 1000.0 - Date::now()) / 60_000.0).ceil() as i64;
    if minutes <= 0 {
        tr!(" · 已到恢复时间，刷新确认")
    } else if minutes >= 1440 {
        tr!(
            " · 约 {0} 天 {1} 小时后",
            minutes / 1440,
            minutes % 1440 / 60
        )
    } else {
        tr!(" · 约 {0} 小时 {1} 分后", minutes / 60, minutes % 60)
    }
}

fn update_time(at: &Value, loading: bool, error: &Value) -> String {
    let failed = !str_val(error).is_empty();
    if at.is_null() || at.as_str() == Some("") {
        return if loading {
            tr!("正在查询…")
        } else if failed {
            tr!("更新失败")
        } else {
            String::new()
        };
    }
    tr!(
        "更新于 {0}{1}",
        date(at, false),
        if loading {
            tr!(" · 正在更新")
        } else if failed {
            tr!(" · 更新失败")
        } else {
            String::new()
        }
    )
}

fn quota_row(quota: &Value, label: &str) -> El {
    let percent = number(&quota["remainingPercent"]);
    let class_name = if percent <= 15.0 { "quota low" } else if quota["key"] == "fable" { "quota fable" } else { "quota" };
    let row = el("div", class_name, "");
    let heading = el("div", "quota-heading", "");
    append(&heading, &[el("span", "", label), el("strong", "", tr!("{0}% 剩余", percent))]);
    let track = el("div", "track", "");
    let fill = el("div", "fill", "");
    style(&fill, "width", &format!("{percent}%"));
    append(&track, &[fill]);
    append(&row, &[heading, track]);
    let time = &quota["resetsAt"];
    if !time.is_null() {
        let recovery = el("div", "quota-time", tr!("恢复：{0}{1}", date(time, true), remaining(time)));
        attr(&recovery, "title", date(time, false));
        append(&row, &[recovery]);
    }
    row
}

fn render_claude(data: &Value) {
    let account = &data["account"];
    let identity = str_val(&account["identity"]);
    text("claude-identity", fallback(identity, "Claude Code"));
    let plan = str_val(&account["plan"]);
    text("claude-plan", plan);
    hidden(&id("claude-plan"), plan.is_empty());
    let usage = id("claude-usage");
    clear(&usage);
    let quotas = seq(&account["windows"]);
    if quotas.is_empty() {
        let message = if yes(&data["loading"]) { tr!("正在读取额度…") }
            else { i18n::message(str_val(&data["accountError"])) };
        append(&usage, &[el("p", "empty", message)]);
    }
    for quota in quotas {
        let label = match str_val(&quota["key"]) {
            "five_hour" => duration(&json!(300)),
            "seven_day" => duration(&json!(10080)),
            "fable" => tr!("Fable 周额度"),
            _ => continue,
        };
        append(&usage, &[quota_row(quota, &label)]);
    }
    set_text(&id("claude-time"), update_time(&account["updatedAt"], yes(&data["loading"]), &data["accountError"]));
}

fn render_usage(state: &Value) {
    let container = id("usage");
    clear(&container);
    let account = &state["account"];
    let identity = str_val(&account["identity"]);
    text(
        "identity",
        if identity.is_empty() {
            tr!("通过本机 Codex 只读接口获取")
        } else {
            identity.into()
        },
    );
    text("plan", tr!(fallback(str_val(&account["plan"]), "本机")));
    let error = i18n::message(fallback(
        str_val(&state["accountError"]),
        str_val(&account["message"]),
    ));
    if account["status"] != "ready" {
        append(
            &container,
            &[el(
                "p",
                "empty",
                if error.is_empty() {
                    tr!("正在读取额度…")
                } else {
                    error
                },
            )],
        );
    } else if !str_val(&state["accountError"]).is_empty() {
        append(&container, &[el("p", "empty", error)]);
    }
    for bucket in seq(&account["buckets"]) {
        if seq(&account["buckets"]).len() > 1 {
            append(
                &container,
                &[el("p", "bucket-name", str_val(&bucket["name"]))],
            );
        }
        for quota in [&bucket["primary"], &bucket["secondary"]]
            .into_iter()
            .filter(|q| q.is_object())
        {
            append(&container, &[quota_row(quota, &duration(&quota["windowDurationMins"]))]);
        }
    }
    text(
        "reset-credits",
        if account["resetCredits"].is_null() {
            String::new()
        } else {
            tr!("可用重置次数：{0}", number(&account["resetCredits"]))
        },
    );
    let time = id("usage-time");
    attr(&time, "title", date(&state["updatedAt"], false));
    let mut updated = update_time(
        &state["updatedAt"],
        state["accountLoading"].as_bool().unwrap_or(yes(&state["loading"])),
        &state["accountError"],
    );
    if yes(&state["accountFromStartupCache"]) {
        updated.push_str(&tr!(" · 上次结果"));
    }
    set_text(&time, updated);
}

fn record_posts(record: &Value) -> Vec<Value> {
    let mut posts: Vec<_> = seq(&record["posts"])
        .iter()
        .filter(|post| {
            ["translation", "text", "url"]
                .iter()
                .any(|key| !str_val(&post[key]).is_empty())
        })
        .cloned()
        .collect();
    let summary = str_val(&record["summary"]);
    if !summary.is_empty() && !posts.iter().any(|p| !str_val(&p["translation"]).is_empty()) {
        if let Some(first) = posts.first_mut() {
            first["translation"] = summary.into();
        } else {
            let complete = record["stage"] == "completed";
            posts.push(
                json!({"translation": summary, "role": if complete {"complete"} else {"announce"},
                "at": record[if complete {"completedAt"} else {"announcedAt"}]}),
            );
        }
    }
    posts
}
fn codex_summary<'a>(record: &'a Value, posts: &'a [Value]) -> &'a str {
    let summary = str_val(&record["summary"]).trim();
    if !summary.is_empty() {
        return summary;
    }
    posts.iter().rev().map(|post| str_val(&post["translation"]).trim())
        .find(|text| !text.is_empty()).unwrap_or("")
}

fn info(record: &Value, posts: &[Value]) -> String {
    let at = posts
        .iter()
        .rev()
        .map(|p| &p["at"])
        .find(|at| !str_val(at).is_empty())
        .or_else(|| {
            ["updatedAt", "completedAt", "announcedAt"]
                .iter()
                .map(|key| &record[key])
                .find(|at| !str_val(at).is_empty())
        });
    let count = if posts.len() == 1 {
        tr!("1 条消息")
    } else {
        tr!("{0} 条消息", posts.len())
    };
    at.map_or_else(
        || count.clone(),
        |at| format!("{} · {count}", date(at, true)),
    )
}
fn badge(record: &Value) -> &'static str {
    if record["stageLabel"] == "已完成" {
        return "badge done";
    }
    match str_val(&record["stage"]) {
        "rolling_out" => "badge",
        "completed" => "badge done",
        _ => "badge pending",
    }
}

fn append_public_facts(messages: &El, detail: &Value) {
    let facts = seq(&detail["facts"]);
    let sources: Vec<_> = seq(&detail["sources"]).iter().filter_map(Value::as_str).collect();
    if facts.is_empty() && sources.is_empty() {
        return;
    }
    let card = el("li", "record-message", "");
    let fields = el("dl", "public-facts", "");
    for fact in facts {
        append(&fields, &[
            el("dt", "", tr!(str_val(&fact["label"]))),
            el("dd", "", str_val(&fact["value"])),
        ]);
    }
    if !sources.is_empty() {
        append(&fields, &[
            el("dt", "", tr!("来源")),
            el("dd", "", sources.join(" · ")),
        ]);
    }
    append(&card, &[fields]);
    append(messages, &[card]);
}

fn pagination(prefix: &str, length: usize, page: usize) -> usize {
    let total = length.div_ceil(PAGE_SIZE).max(1);
    let page = page.clamp(1, total);
    disabled(&id(&format!("{prefix}-prev")), page == 1);
    disabled(&id(&format!("{prefix}-next")), page == total);
    text(
        &format!("{prefix}-page"),
        tr!("第 {0} / {1} 页", page, total),
    );
    page
}
fn next_page(page: usize, delta: &str) -> usize {
    page.saturating_add_signed(delta.parse().unwrap_or(0))
        .max(1)
}

fn hide_tip() {
    PENDING_TOOLTIP.with_borrow_mut(|pending| {
        if let Some((timer, _)) = pending.take() {
            window().clear_timeout_with_handle(timer);
        }
    });
    hidden(&id("panel-tooltip"), true);
}
fn show_tip(target: &El, text: &str) {
    if text.is_empty() || !target.is_connected() {
        return;
    }
    let tip = id("panel-tooltip");
    set_text(&tip, text);
    hidden(&tip, false);
    let anchor = target.get_bounding_client_rect();
    let panel = body().get_bounding_client_rect();
    let tip_rect = tip.get_bounding_client_rect();
    let x = (anchor.left() - panel.left())
        .min(panel.width() - tip_rect.width() - 10.0)
        .max(10.0);
    let below = anchor.bottom() - panel.top() + 6.0;
    let y = if below + tip_rect.height() <= panel.height() - 10.0 {
        below
    } else {
        anchor.top() - panel.top() - tip_rect.height() - 6.0
    };
    style(&tip, "left", &format!("{x}px"));
    style(&tip, "top", &format!("{}px", y.max(10.0)));
}
fn clipped_tooltip(target: &El, content: &str) {
    let handler = {
        let target = target.clone();
        let content = content.to_owned();
        move || {
            if id("panel-tooltip").hidden() && target.scroll_width() > target.client_width() {
                show_tip(&target, &content);
            }
        }
    };
    for event in ["pointerenter", "pointermove"] {
        let show = handler.clone();
        on(target, event, move |_| show());
    }
    on(target, "pointerleave", |_| hide_tip());
}

fn model_tooltip(target: &El, content: &str) {
    let show = {
        let target = target.clone();
        let content = content.to_owned();
        move || show_tip(&target, &content)
    };
    let hover = show.clone();
    on(target, "pointerenter", move |_| {
        hide_tip();
        let callback = Closure::<dyn FnMut()>::new(hover.clone());
        if let Ok(timer) = window().set_timeout_with_callback_and_timeout_and_arguments_0(
            callback.as_ref().unchecked_ref(),
            MODEL_TOOLTIP_DELAY_MS,
        ) {
            PENDING_TOOLTIP.replace(Some((timer, callback)));
        }
    });
    on(target, "pointerleave", |_| hide_tip());
    on(target, "focus", move |_| {
        hide_tip();
        show();
    });
    on(target, "blur", |_| hide_tip());
}

impl Panel {
    fn active_feed<'a>(&self, state: &'a Value) -> &'a Value {
        if self.provider == "claude" { &state["claude"] } else { state }
    }

    fn render_records(&mut self, state: &Value) {
        let state = self.active_feed(state);
        hide_tip();
        let list = id("records");
        let focused = document()
            .active_element()
            .and_then(|el| el.get_attribute("data-record-id"));
        clear(&list);
        let records = records(state);
        self.record_page = pagination("record", records.len(), self.record_page);
        for record in records
            .iter()
            .skip((self.record_page - 1) * PAGE_SIZE)
            .take(PAGE_SIZE)
        {
            let record_id = str_val(&record["id"]).to_owned();
            let posts = record_posts(record);
            let row = el("button", "record", "");
            attr(&row, "type", "button");
            attr(&row, "data-record-id", &record_id);
            attr(&row, "aria-controls", "record-detail");
            let heading = el("span", "record-title", "");
            append(&heading, &[el("strong", "", str_val(&record["title"]))]);
            let copy = el("span", "record-copy", "");
            append(
                &copy,
                &[heading, el("span", "record-meta", info(record, &posts))],
            );
            let status = if self.provider == "claude" {
                self.public_details.get(&record_id)
                    .filter(|detail| !str_val(&detail["stageLabel"]).is_empty())
                    .unwrap_or(record)
            } else {
                record
            };
            let stage = tr!(str_val(&status["stageLabel"]));
            if !stage.is_empty() {
                append(&copy, &[el("span", &format!("record-stage {}", badge(status)), stage)]);
            }
            if self.provider == "claude" {
                self.load_public_detail(record);
            }
            let summary = if self.provider == "claude" {
                self.public_details.get(&record_id).map(|detail| str_val(&detail["summary"]))
            } else {
                Some(codex_summary(record, &posts))
            };
            if let Some(summary) = summary.filter(|text| !text.is_empty()) {
                let snippet = el("span", "record-summary", summary);
                clipped_tooltip(&snippet, summary);
                append(&copy, &[snippet]);
            }
            let arrow = el("span", "record-chevron", "");
            attr(&arrow, "aria-hidden", "true");
            append(&row, &[copy, arrow]);
            let selected = record_id.clone();
            click(&row, move || {
                PANEL.with_borrow_mut(|ui| ui.open_record(&selected))
            });
            append(&list, &[row.clone()]);
            if focused.as_deref() == Some(&record_id) {
                focus(&row);
            }
        }
        if records.is_empty() {
            append(
                &list,
                &[el(
                    "p",
                    "empty",
                    tr!(if state["feedLoading"]
                        .as_bool()
                        .unwrap_or(yes(&state["loading"]))
                    {
                        "正在读取最新记录…"
                    } else {
                        "记录暂不可用，可刷新或打开数据源查看。"
                    }),
                )],
            );
        }
        let failures: Vec<_> = seq(&state["sources"])
            .iter()
            .filter(|s| !yes(&s["ok"]))
            .map(|s| {
                let error = i18n::message(str_val(&s["error"]));
                format!(
                    "{}：{}",
                    str_val(&s["name"]),
                    if error.is_empty() {
                        tr!("暂不可用")
                    } else {
                        error
                    }
                )
            })
            .collect();
        let status = id("feed-status");
        let mut message = failures.join("；");
        if !message.is_empty() && !records.is_empty() {
            message.push_str(&tr!(
                "。显示缓存（上次成功更新于 {0}）。",
                date(&state["feedUpdatedAt"], false)
            ));
        }
        hidden(&status, message.is_empty());
        attr(&status, "title", &message);
        attr(&status, "aria-label", &message);
    }

    fn load_public_detail(&mut self, record: &Value) {
        let key = str_val(&record["id"]).to_owned();
        if self.public_details.contains_key(&key) || self.public_detail_errors.contains(&key)
            || !self.public_detail_pending.insert(key.clone())
        {
            return;
        }
        let provider = self.provider.clone();
        let record = record.clone();
        spawn_local(async move {
            let result = invoke("public_feed_detail", json!({"id":key,"provider":provider})).await;
            PANEL.with_borrow_mut(|ui| {
                ui.public_detail_pending.remove(&key);
                match result {
                    Ok(detail) => { ui.public_details.insert(key.clone(), detail); }
                    Err(_) => { ui.public_detail_errors.insert(key.clone()); }
                }
                if ui.provider == provider {
                    if ui.record_id.as_deref() == Some(key.as_str()) {
                        ui.render_detail(&record);
                    } else if ui.record_id.is_none() {
                        ui.render_records(&ui.state.clone());
                    }
                }
            });
        });
    }

    fn open_record(&mut self, key: &str) {
        let Some(record) = records(self.active_feed(&self.state))
            .iter()
            .find(|r| r["id"] == key)
            .cloned()
        else {
            return;
        };
        self.old_scroll = ov().scroll_top();
        self.record_id = Some(key.into());
        if self.provider == "claude" {
            self.public_detail_errors.remove(key);
            self.load_public_detail(&record);
        }
        self.render_detail(&record);
        self.show_detail(true);
        id("record-detail-body").set_scroll_top(0);
        focus(&id("record-back"));
    }

    fn render_claude_detail(&self, record: &Value) {
        let details = self.public_details.get(str_val(&record["id"]));
        let detail = details.unwrap_or(record);
        text("record-detail-title", str_val(&detail["title"]));
        let stage = id("record-detail-stage");
        let label = str_val(&detail["stageLabel"]);
        stage.set_class_name(badge(detail));
        set_text(&stage, tr!(label));
        hidden(&stage, label.is_empty());
        text("record-detail-info", date(&record["updatedAt"], true));
        let desc = id("record-detail-summary");
        set_text(&desc, details.map_or("", |item| str_val(&item["summary"])));
        hidden(&desc, details.is_none());
        let original = id("record-original");
        hidden(&original, false);
        attr(&original, "data-url", str_val(&record["link"]));
        let messages = id("record-messages");
        clear(&messages);
        if details.is_none() {
            append(&messages, &[el("li", "muted", if self.public_detail_errors.contains(str_val(&record["id"])) {
                tr!("暂未读取到完整动态，请查看原文。")
            } else { tr!("正在读取详情…") })]);
            return;
        }
        append_public_facts(&messages, detail);
    }

    fn render_detail(&self, record: &Value) {
        if self.provider == "claude" {
            self.render_claude_detail(record);
            return;
        }
        let posts = record_posts(record);
        text("record-detail-title", str_val(&record["title"]));
        let stage = id("record-detail-stage");
        stage.set_class_name(badge(record));
        let label = tr!(str_val(&record["stageLabel"]));
        set_text(&stage, &label);
        hidden(&stage, label.is_empty());
        text("record-detail-info", info(record, &posts));
        let desc = id("record-detail-summary");
        let summary = codex_summary(record, &posts);
        set_text(&desc, summary);
        hidden(&desc, summary.is_empty());
        let original = id("record-original");
        let url = str_val(&record["link"]);
        hidden(&original, url.is_empty());
        attr(&original, "data-url", url);
        let body = id("record-detail-body");
        let scroll = body.scroll_top();
        let messages = id("record-messages");
        clear(&messages);
        for (index, post) in posts.iter().enumerate() {
            let row = el("li", "record-message", "");
            let meta = el("div", "message-meta", "");
            let at = str_val(&post["at"]);
            let datetime = el(
                "time",
                "",
                if at.is_empty() {
                    tr!("发布时间暂不可用")
                } else {
                    date(&post["at"], true)
                },
            );
            if !at.is_empty() {
                attr(&datetime, "datetime", at);
            }
            let role = match str_val(&post["role"]) {
                "announce" => "预告",
                "update" => "进展",
                "complete" => "完成",
                _ => "消息",
            };
            append(&meta, &[el("strong", "", tr!(role)), datetime]);
            append(&row, &[meta]);
            let translation = str_val(&post["translation"]);
            if !translation.is_empty() {
                append(&row, &[el("p", "message-text", translation)]);
            }
            let actions = el("div", "message-actions", "");
            if let Some(original) = post["text"].as_str().filter(|text| !text.is_empty()) {
                let key = json!([post["url"], post["at"], post["role"], original]).to_string();
                let english = el("p", "message-text english-text", original);
                let english_id = format!("record-english-{index}");
                attr(&english, "id", &english_id);
                attr(&english, "lang", "en");
                let toggle = el("button", "link", "");
                attr(&toggle, "type", "button");
                attr(&toggle, "aria-controls", &english_id);
                let draw = {
                    let english = english.clone();
                    let toggle = toggle.clone();
                    move |expanded: bool| {
                        hidden(&english, !expanded);
                        set_text(
                            &toggle,
                            tr!(if expanded {
                                "收起英文"
                            } else {
                                "查看英文"
                            }),
                        );
                        flag(&toggle, "aria-expanded", expanded);
                    }
                };
                draw(self.expanded.contains(&key));
                let english_click = english.clone();
                click(&toggle, move || {
                    let expanded = english_click.hidden();
                    PANEL.with_borrow_mut(|ui| {
                        if expanded {
                            ui.expanded.insert(key.clone());
                        } else {
                            ui.expanded.remove(&key);
                        }
                    });
                    draw(expanded);
                });
                append(&row, &[english]);
                append(&actions, &[toggle]);
            }
            if let Some(url) = post["url"]
                .as_str()
                .filter(|url| !url.is_empty())
                .map(str::to_owned)
            {
                let button = el("button", "link message-original", tr!("查看原文 ↗"));
                attr(&button, "type", "button");
                click(&button, move || open(url.clone()));
                append(&actions, &[button]);
            }
            if actions.child_element_count() > 0 {
                append(&row, &[actions]);
            }
            append(&messages, &[row]);
        }
        if posts.is_empty() {
            append(&messages, &[el("li", "empty", tr!("暂无消息正文。"))]);
        }
        body.set_scroll_top(scroll);
    }

    fn show_detail(&mut self, show: bool) {
        hide_tip();
        if !show {
            self.expanded.clear();
        }
        hidden(&id("record-detail"), !show);
        hidden(&id("overview-header"), show);
        hidden(&ov(), show);
        hidden(&id("overview-footer"), show);
        hidden(
            &query(".provider-tabs"),
            show || has_class(&body(), "single-provider"),
        );
    }

    fn back(&mut self) {
        let previous = self.record_id.take();
        let state = self.state.clone();
        if let Some(index) = records(self.active_feed(&state))
            .iter()
            .position(|r| r["id"].as_str() == previous.as_deref())
        {
            self.record_page = index / PAGE_SIZE + 1;
        }
        self.render_records(&state);
        self.show_detail(false);
        let trigger = all("[data-record-id]")
            .into_iter()
            .find(|row| Some(get_attr(row, "data-record-id")) == previous)
            .unwrap_or_else(|| id("history-title"));
        ov().set_scroll_top(self.old_scroll);
        focus(&trigger);
        self.fit();
    }

    fn render_models(&mut self, state: &Value) {
        hide_tip();
        let data = &state["models"];
        let list = id("model-list");
        let scroll = list.scroll_top();
        clear(&list);
        let template = update_time(&data["updatedAt"], yes(&data["loading"]), &data["error"]);
        text(
            "model-status",
            tr!(
                "{0} · 每{1}分钟更新",
                template,
                state["refreshMinutes"]["models"].as_u64().unwrap_or(10)
            ),
        );
        if !str_val(&data["error"]).is_empty() {
            append(
                &list,
                &[el("p", "empty", i18n::message(str_val(&data["error"])))],
            );
        }
        let models = models::items(state);
        let values: Vec<_> = models
            .iter()
            .map(|model| models::display(model, Date::now()))
            .collect();
        self.model_fingerprint = serde_json::to_string(&values).unwrap_or_default();
        for (model, value) in models.iter().zip(values) {
            let row = el("article", "model-row", "");
            attr(&row, "data-model-id", &model.id);
            let info = el("div", "model-info", "");
            append(
                &info,
                &[
                    model_icon(&value.icon_url, value.icon_template),
                    el("h3", "model-name", &value.name),
                ],
            );
            if !value.description.is_empty() {
                attr(&row, "data-description", &value.description);
                row.set_tab_index(0);
                attr(&row, "aria-describedby", "panel-tooltip");
                model_tooltip(&row, &value.description);
            }
            let tags = el("div", "model-badges", "");
            for tag in value.badges {
                append(
                    &tags,
                    &[el(
                        "span",
                        &format!("badge model-badge {}", tag.kind),
                        tag.label,
                    )],
                );
            }
            append(&info, &[tags]);
            let rate = el("div", "model-rate", "");
            if !value.original.is_empty() {
                append(&rate, &[el("s", "muted", value.original)]);
            }
            append(&rate, &[el("span", "", value.credits)]);
            append(&row, &[info, rate]);
            append(&list, &[row]);
        }
        if list.child_element_count() == 0 {
            append(
                &list,
                &[el(
                    "p",
                    "empty",
                    tr!(if yes(&data["loading"]) {
                        "正在读取模型…"
                    } else {
                        "暂无模型数据，可点击刷新。"
                    }),
                )],
            );
        }
        list.set_scroll_top(scroll);
    }

    fn render_workbuddy(&mut self, state: &Value) {
        let data = &state["workbuddy"];
        let account = &data["account"];
        let name = str_val(&account["identity"]);
        text(
            "workbuddy-identity",
            if name.is_empty() {
                tr!("本机 WorkBuddy 账号")
            } else {
                name.into()
            },
        );
        text(
            "workbuddy-plan",
            tr!(fallback(str_val(&account["plan"]), "WorkBuddy")),
        );
        let usage = id("workbuddy-usage");
        let time = id("workbuddy-time");
        attr(&time, "title", date(&data["updatedAt"], false));
        set_text(
            &time,
            update_time(&data["updatedAt"], yes(&data["loading"]), &data["error"]),
        );
        clear(&usage);
        let message = i18n::message(str_val(&data["error"]));
        let ready = account["status"] == "ready";
        if ready {
            if !message.is_empty() {
                append(&usage, &[el("p", "empty", message)]);
            }
            let balance = el("div", "credit-balance", "");
            append(
                &balance,
                &[
                    el("strong", "", credits(&account["balance"], true)),
                    el("span", "muted", tr!("总剩余积分")),
                ],
            );
            let categories = el("div", "credit-categories", "");
            for (kind, label) in [
                ("base", "套餐基础积分"),
                ("reward", "平台奖励积分"),
                ("purchased", "购买积分"),
                ("bonus", "套餐赠送积分"),
                ("other", "其他积分"),
            ] {
                let breakdown = &account["breakdown"];
                if matches!(kind, "bonus" | "other") && number(&breakdown[kind]) == 0.0 {
                    continue;
                }
                let item = el("div", "credit-category", "");
                attr(&item, "data-kind", kind);
                append(
                    &item,
                    &[
                        el("span", "muted", tr!(label)),
                        el(
                            "strong",
                            "",
                            if breakdown.is_object() {
                                credits(&breakdown[kind], false)
                            } else {
                                "—".into()
                            },
                        ),
                    ],
                );
                append(&categories, &[item]);
            }
            append(&usage, &[balance, categories]);
        } else {
            append(
                &usage,
                &[el(
                    "p",
                    "empty",
                    if !message.is_empty() {
                        message
                    } else {
                        tr!(if yes(&data["loading"]) {
                            "正在读取积分…"
                        } else {
                            "积分暂不可用，可手动刷新。"
                        })
                    },
                )],
            );
        }
        let shown = option_on(&state["showWorkBuddyHistory"]);
        hidden(&id("workbuddy-history"), !shown);
        if !shown {
            self.period = "valid".into();
            self.credit_pages = [1; 2];
            hide_tip();
            return;
        }
        let details = id("workbuddy-details");
        let scroll = details.scroll_top();
        clear(&details);
        for button in all("[data-credit-period]") {
            flag(
                &button,
                "aria-pressed",
                get_attr(&button, "data-credit-period") == self.period,
            );
        }
        let is_models = self.period == "models";
        hidden(&details, is_models);
        hidden(&id("workbuddy-models"), !is_models);
        hidden(&id("credit-pagination"), is_models);
        if is_models {
            self.render_models(state);
            return;
        }

        let expired = self.period == "expired";
        let now = Date::now();
        let field = if expired {
            "expiredCreditDetails"
        } else {
            "creditDetails"
        };
        let mut items: Vec<_> = seq(&account[field])
            .iter()
            .filter(|item| expired || parse_date(&item["expiresAt"]) > now)
            .collect();
        if !expired {
            items.sort_by(|a, b| {
                (number(&b["remaining"]) > 0.0)
                    .cmp(&(number(&a["remaining"]) > 0.0))
                    .then_with(|| {
                        parse_date(&a["expiresAt"]).total_cmp(&parse_date(&b["expiresAt"]))
                    })
            });
        }
        let index = usize::from(expired);
        let page = pagination("credit", items.len(), self.credit_pages[index]);
        self.credit_pages[index] = page;
        for item in items
            .into_iter()
            .skip((page - 1) * PAGE_SIZE)
            .take(PAGE_SIZE)
        {
            let hours = (parse_date(&item["expiresAt"]) - now) / 3_600_000.0;
            let row = el("article", "credit-detail", "");
            let heading = el("div", "credit-detail-title", "");
            append(&heading, &[el("h3", "", tr!(str_val(&item["name"])))]);
            if !expired {
                if hours <= 24.0 {
                    append(
                        &heading,
                        &[el("span", "badge critical", tr!("24小时内到期"))],
                    );
                } else if hours <= 168.0 {
                    append(
                        &heading,
                        &[el(
                            "span",
                            "badge pending",
                            tr!("{0}天内到期", (hours / 24.0).ceil()),
                        )],
                    );
                }
            }
            append(
                &heading,
                &[el(
                    "span",
                    "credit-remaining",
                    tr!("剩余 {0}", credits(&item["remaining"], false)),
                )],
            );
            let meta = el("div", "credit-detail-meta", "");
            let expires = date(&item["expiresAt"], false);
            let expiry = el("time", "", tr!("到期时间 {0}", expires));
            attr(&expiry, "title", &expires);
            append(
                &meta,
                &[
                    expiry,
                    el(
                        "span",
                        "",
                        tr!(
                            "已用 {0}/{1}",
                            credits(&item["used"], false),
                            credits(&item["total"], false)
                        ),
                    ),
                ],
            );
            let track = el("div", "track credit-track", "");
            let fill = el("div", "fill", "");
            let total = number(&item["total"]);
            let width = if total > 0.0 {
                (number(&item["used"]) / total * 100.0).clamp(0.0, 100.0)
            } else {
                0.0
            };
            style(&fill, "width", &format!("{width}%"));
            append(&track, &[fill]);
            append(&row, &[heading, meta, track]);
            append(&details, &[row]);
        }
        if details.child_element_count() == 0 {
            let error = str_val(
                &account[if expired {
                    "expiredDetailsError"
                } else {
                    "detailsError"
                }],
            );
            let fallback = if yes(&data["loading"]) {
                "正在读取明细…"
            } else if !ready {
                "查询成功后展示积分明细。"
            } else if !account[field].is_array() {
                "积分明细暂不可用，请刷新后重试。"
            } else if expired {
                "暂无已过期积分。"
            } else {
                "暂无有效期内积分。"
            };
            append(
                &details,
                &[el(
                    "p",
                    "empty",
                    if error.is_empty() {
                        tr!(fallback)
                    } else {
                        i18n::message(error)
                    },
                )],
            );
        }
        details.set_scroll_top(scroll);
    }

    fn render(&mut self, state: Value) {
        if !state.is_object() {
            return;
        }
        hide_tip();
        let codex = enabled(&state, "codex");
        let workbuddy = enabled(&state, "workbuddy");
        let claude = enabled(&state, "claude");
        if !enabled(&state, &self.provider) {
            self.reset_provider();
            let candidate = str_val(&state["provider"]);
            self.provider =
                if matches!(candidate, "codex" | "claude" | "workbuddy") && enabled(&state, candidate) {
                    candidate
                } else if codex {
                    "codex"
                } else if claude {
                    "claude"
                } else {
                    "workbuddy"
                }
                .into();
            self.revision += 1;
        }
        let claude_active = self.provider == "claude";
        let feed = if claude_active { claude && option_on(&state["showClaudeFeed"]) }
            else { codex && option_on(&state["showResetFeed"]) };
        let history = option_on(&state["showWorkBuddyHistory"]);
        let work = self.provider == "workbuddy";
        class(&body(), "single-provider", [codex, claude, workbuddy].into_iter().filter(|on| *on).count() < 2);
        let minutes = |provider: &str, fallback| {
            state["refreshMinutes"][provider]
                .as_u64()
                .unwrap_or(fallback)
        };
        let mut codex_parts = vec![tr!("本机额度每 {0} 分钟", minutes("codex", 1))];
        if option_on(&state["showResetFeed"]) {
            codex_parts.push(tr!("公开额度动态每 {0} 分钟", minutes("feed", 10)));
        }
        let label = if history {
            "积分余额与明细"
        } else {
            "积分余额"
        };
        let mut work_parts = vec![tr!("{0}每 {1} 分钟", tr!(label), minutes("workbuddy", 5))];
        if history {
            work_parts.push(tr!("模型倍率与优惠每 {0} 分钟", minutes("models", 10)));
        }
        let align = feed && workbuddy && history;
        let mut claude_parts = vec![tr!("本机额度每 {0} 分钟", minutes("claude", 10))];
        if option_on(&state["showClaudeFeed"]) {
            claude_parts.push(tr!("公开额度动态每 {0} 分钟", minutes("claudeFeed", 10)));
        }
        for (provider, parts, active) in [
            ("codex", codex_parts, !work && !claude_active),
            ("claude", claude_parts, claude_active),
            ("workbuddy", work_parts, work),
        ] {
            let summary = id(&format!("{provider}-refresh-summary"));
            set_text(&summary, tr!("自动刷新：{0}", parts.join(" · ")));
            hidden(&summary, !active && !align);
            flag(&summary, "aria-hidden", !active);
        }
        let public_history = id("reset-history");
        let target = id(if claude_active { "claude-content" } else { "codex-content" });
        if public_history.parent_element().map(|parent| parent.id()).as_deref() != Some(target.id().as_str()) {
            append(&target, &[public_history.clone()]);
        }
        attr(&id("feed-home"), "data-url", if claude_active {
            "https://airesetalert.com/claude-code/"
        } else { "https://codex-reset.pro/" });
        hidden(&public_history, !feed);
        let scroll = ov().scroll_top();
        let loading = if work {
            yes(&state[if self.period == "models" {
                "models"
            } else {
                "workbuddy"
            }]["loading"])
        } else if claude_active {
            yes(&state["claude"]["loading"])
        } else {
            state["accountLoading"].as_bool().unwrap_or(yes(&state["loading"]))
        };
        disabled(&id("refresh"), loading);
        text("refresh", tr!(if loading { "读取中…" } else { "刷新" }));
        hidden(&id("codex-content"), work || claude_active);
        hidden(&id("claude-content"), !claude_active);
        hidden(&id("workbuddy-content"), !work);
        for tab in all("[data-provider]") {
            let provider = get_attr(&tab, "data-provider");
            let enabled = enabled(&state, &provider);
            hidden(&tab, !enabled);
            let active = enabled && provider == self.provider;
            flag(&tab, "aria-selected", active);
            tab.set_tab_index(if active { 0 } else { -1 });
        }
        render_usage(&state);
        render_claude(&state["claude"]);
        if feed {
            self.render_records(&state);
        } else {
            self.record_page = 1;
            clear(&id("records"));
        }
        self.render_workbuddy(&state);
        let detail = if !work && feed {
            records(self.active_feed(&state))
                .iter()
                .find(|r| r["id"].as_str() == self.record_id.as_deref())
        } else {
            None
        };
        if detail.is_none() {
            self.record_id = None;
        }
        self.show_detail(detail.is_some());
        if let Some(record) = detail {
            self.render_detail(record);
        } else {
            ov().set_scroll_top(scroll);
        }
        class(&body(), "compact-view", if work { !history } else { !feed });
        self.state = state;
        self.fit();
    }

    fn reset_provider(&mut self) {
        self.record_id = None;
        self.record_page = 1;
        self.credit_pages = [1; 2];
        self.period = "valid".into();
        for target in [id("workbuddy-details"), id("model-list"), ov()] {
            target.set_scroll_top(0);
        }
    }
    fn select(&mut self, provider: &str) {
        if provider == self.provider || !enabled(&self.state, provider) {
            return;
        }
        self.reset_provider();
        self.provider = provider.to_owned();
        self.revision += 1;
        let revision = self.revision;
        self.render(self.state.clone());
        ov().set_scroll_top(0);
        let provider = provider.to_owned();
        spawn_local(async move {
            if let Ok(state) = invoke("codex_monitor_select", json!({"provider":provider})).await {
                PANEL.with_borrow_mut(|ui| {
                    if ui.revision == revision {
                        ui.render(state);
                    }
                });
            }
        });
    }

    fn fit(&mut self) {
        if let Some(frame) = self.fit_frame.take() {
            let _ = window().cancel_animation_frame(frame);
        }
        if ov().hidden() {
            return;
        }
        let groups: Vec<_> = ["codex", "claude", "workbuddy"].into_iter()
            .filter(|provider| enabled(&self.state, provider))
            .map(|provider| id(&format!("{provider}-content")))
            .collect();
        let cards: Vec<_> = groups.iter()
            .map(|group| group.query_selector(".account-card").unwrap().unwrap().unchecked_into::<El>())
            .collect();
        let feet: Vec<_> = groups.iter()
            .map(|group| group.query_selector(".account-foot, #workbuddy-time").unwrap().unwrap().unchecked_into::<El>())
            .collect();
        let saved_visibility: Vec<_> = groups.iter().map(|group| group.hidden()).collect();
        for group in &groups {
            hidden(group, false);
        }
        for elements in [&feet, &cards] {
            for element in elements {
                style(element, "min-height", "");
            }
            let height = elements.iter().map(|el| el.get_bounding_client_rect().height())
                .fold(0.0, f64::max).ceil();
            for element in elements {
                style(element, "min-height", &format!("{height}px"));
            }
        }
        for (group, hide) in groups.iter().zip(saved_visibility) {
            hidden(group, hide);
        }
        if !has_class(&body(), "compact-view") {
            return;
        }
        let provider = self.provider.clone();
        let card = query(&format!("#{provider}-content .account-card"));
        let callback = Closure::once_into_js(move || {
            let overview = ov();
            if overview.hidden() {
                return;
            }
            let footer = id("overview-footer");
            let chrome = overview.get_bounding_client_rect().top()
                - body().get_bounding_client_rect().top()
                + numeric_style(&footer, "margin-top")
                + footer.get_bounding_client_rect().height();
            let height = (card.offset_height() as f64 + chrome)
                .ceil()
                .clamp(240.0, WINDOW_HEIGHT);
            send(
                "codex_monitor_fit",
                json!({"provider": provider, "height":height}),
            );
        });
        self.fit_frame = window()
            .request_animation_frame(callback.unchecked_ref())
            .ok();
    }
}

fn model_icon(url: &str, template: bool) -> El {
    if url.is_empty() {
        let icon = el("span", "model-icon model-icon-fallback", "");
        attr(&icon, "aria-hidden", "true");
        return icon;
    }
    let icon = el(
        "img",
        if template {
            "model-icon model-icon-image model-icon-template"
        } else {
            "model-icon model-icon-image"
        },
        "",
    );
    for (name, value) in [
        ("aria-hidden", "true"),
        ("alt", ""),
        ("draggable", "false"),
        ("referrerpolicy", "no-referrer"),
    ] {
        attr(&icon, name, value);
    }
    let old = icon.clone();
    on(&icon, "error", move |_| {
        if let Some(parent) = old.parent_node() {
            let _ = parent.replace_child(&model_icon("", false), &old);
        }
    });
    attr(&icon, "src", url);
    icon
}

pub fn start() {
    let tip = el("div", "panel-tip", "");
    attr(&tip, "id", "panel-tooltip");
    attr(&tip, "role", "tooltip");
    hidden(&tip, true);
    append(&body(), &[tip]);
    capture(&document(), "scroll", true, |_| hide_tip());
    on(&document(), "visibilitychange", |_| hide_tip());
    on(&window(), "blur", |_| hide_tip());
    on(&document(), "keydown", |event| {
        if key(&event) == "Escape" {
            hide_tip();
        }
    });
    click(&id("record-back"), || PANEL.with_borrow_mut(Panel::back));
    click(&id("record-original"), || {
        open(get_attr(&id("record-original"), "data-url"))
    });
    for button in all("[data-url]:not(#record-original)") {
        let link = button.clone();
        click(&button, move || open(get_attr(&link, "data-url")));
    }
    on(&document(), "click", |event| {
        let root: Node = document().document_element().unwrap().into();
        if event_target(&event).is_some_and(|node| node.is_same_node(Some(&root))) {
            send("codex_monitor_hide", json!({}));
        }
    });
    for tab in all("[data-provider]") {
        let provider = get_attr(&tab, "data-provider");
        click(&tab, move || {
            PANEL.with_borrow_mut(|ui| ui.select(&provider))
        });
        on(&tab, "keydown", |event| {
            let key = key(&event);
            if !matches!(key.as_str(), "ArrowLeft" | "ArrowRight" | "Home" | "End") {
                return;
            }
            event.prevent_default();
            let tabs: Vec<_> = all("[data-provider]")
                .into_iter()
                .filter(|tab| !tab.hidden())
                .collect();
            if tabs.is_empty() {
                return;
            }
            let selected = PANEL.with_borrow(|ui| {
                tabs.iter()
                    .position(|tab| get_attr(tab, "data-provider") == ui.provider)
                    .unwrap_or(0)
            });
            let next = match key.as_str() {
                "Home" => 0,
                "End" => tabs.len() - 1,
                "ArrowLeft" => (selected + tabs.len() - 1) % tabs.len(),
                _ => (selected + 1) % tabs.len(),
            };
            let provider = get_attr(&tabs[next], "data-provider");
            PANEL.with_borrow_mut(|ui| ui.select(&provider));
            focus(&tabs[next]);
        });
    }
    for (attribute, subgroup) in [
        ("data-credit-period", "period"),
        ("data-credit-page", "credits"),
        ("data-record-page", "records"),
    ] {
        for button in all(&format!("[{attribute}]")) {
            let value = get_attr(&button, attribute);
            click(&button, move || {
                PANEL.with_borrow_mut(|ui| {
                    let state = ui.state.clone();
                    if state.is_null() {
                        return;
                    }
                    match subgroup {
                        "period" if option_on(&state["showWorkBuddyHistory"]) => {
                            id("workbuddy-details").set_scroll_top(0);
                            id("model-list").set_scroll_top(0);
                            ui.period = value.clone();
                            ui.render(state);
                        }
                        "credits" => {
                            id("workbuddy-details").set_scroll_top(0);
                            let index = usize::from(ui.period == "expired");
                            ui.credit_pages[index] = next_page(ui.credit_pages[index], &value);
                            ui.render_workbuddy(&state);
                        }
                        "records" => {
                            ui.record_page = next_page(ui.record_page, &value);
                            ui.render_records(&state);
                        }
                        _ => {}
                    }
                })
            });
        }
    }
    click(&id("refresh"), || {
        let (revision, provider) = PANEL.with_borrow(|ui| {
            (
                ui.revision,
                if ui.provider == "workbuddy" && ui.period == "models" {
                    "models".into()
                } else {
                    ui.provider.clone()
                },
            )
        });
        spawn_local(async move {
            match invoke("codex_monitor_refresh", json!({"provider":provider})).await {
                Ok(state) => PANEL.with_borrow_mut(|ui| {
                    if ui.revision == revision {
                        ui.render(state);
                    }
                }),
                Err(_) => {
                    disabled(&id("refresh"), false);
                    text("refresh", tr!("刷新"));
                }
            }
        });
    });
    listen("codex-monitor-updated", |value| {
        PANEL.with_borrow_mut(|ui| ui.render(value))
    });
    listen("codex-monitor-reset-expanded", |_| {
        PANEL.with_borrow_mut(|ui| {
            ui.record_id = None;
            ui.render(ui.state.clone());
        })
    });
    listen("meternest-locale", |value| {
        i18n::set(value);
        PANEL.with_borrow_mut(|ui| ui.render(ui.state.clone()));
    });
    spawn_local(async move {
        match invoke("codex_monitor_read", json!({})).await {
            Ok(state) => PANEL.with_borrow_mut(|ui| {
                if ui.revision == 0 {
                    ui.provider = fallback(str_val(&state["provider"]), "codex").into();
                }
                ui.render(state);
            }),
            Err(_) => text("usage", tr!("面板暂不可用，请关闭后重试。")),
        }
    });
    let timer = Closure::<dyn FnMut()>::new(|| {
        PANEL.with_borrow_mut(|ui| {
            if document().hidden()
                || ui.state.is_null()
                || !option_on(&ui.state["showWorkBuddyHistory"])
                || ui.provider != "workbuddy"
                || ui.period != "models"
            {
                return;
            }
            let values: Vec<_> = models::items(&ui.state)
                .iter()
                .map(|m| models::display(m, Date::now()))
                .collect();
            if serde_json::to_string(&values).unwrap_or_default() != ui.model_fingerprint {
                ui.render_models(&ui.state.clone());
            }
        })
    });
    if let Ok(handle) = window().set_interval_with_callback_and_timeout_and_arguments_0(
        timer.as_ref().unchecked_ref(),
        1000,
    ) {
        let callback = timer.into_js_value();
        on(&window(), "beforeunload", move |_| {
            window().clear_interval_with_handle(handle);
            let _: &JsValue = &callback;
        });
    }
}
