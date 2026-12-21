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
const WINDOW_HEIGHT: f64 = 664.0;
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
    let value = el("strong", "", percent.to_string());
    let suffix = tr!("{0}% 剩余", "");
    append(&value, &[el("small", "", "%"), el("span", "", suffix.trim_matches(['%', ' ']))]);
    append(&heading, &[el("span", "", label.replace("小时额度", " 小时额度").replace("周额度", " 周额度")), value]);
    let track = el("div", "track", "");
    let fill = el("div", "fill", "");
    style(&fill, "width", &format!("{percent}%"));
    append(&track, &[fill]);
    append(&row, &[heading, track]);
    let time = &quota["resetsAt"];
    if !time.is_null() {
        let recovery = el("div", "quota-time", tr!("恢复于 {0}", date(time, true)));
        append(&recovery, &[el("span", "", remaining(time).trim_start_matches([' ', '·']))]);
        attr(&recovery, "title", date(time, false));
        append(&row, &[recovery]);
    }
    row
}

thread_local! {
    static PREVIEW_ACCOUNT: RefCell<String> = const { RefCell::new(String::new()) };
}

fn plan_label(plan: &str) -> String {
    if plan.is_empty() {
        return tr!("本机");
    }
    plan.split(['_', '-', ' ']).filter(|word| !word.is_empty()).map(|word| {
        let mut chars = word.chars();
        match chars.next() {
            Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
            None => String::new(),
        }
    }).collect::<Vec<_>>().join(" ")
}

fn account_picker<'a>(accounts: &'a [Value], work: bool) -> Option<&'a Value> {
    let picker = if work { "points-account-picker" } else { "quota-account-picker" };
    let menu = if work { "points-account-options" } else { "quota-account-options" };
    let select = id(menu);
    let previous = PREVIEW_ACCOUNT.with_borrow(Clone::clone);
    let selected = accounts.iter().find(|row| row["id"] == previous && !yes(&row["active"]));
    let selected_id = selected.map_or("", |row| str_val(&row["id"]));
    PREVIEW_ACCOUNT.replace(selected_id.into());
    let options = std::iter::once((String::new(), tr!("当前登录")))
        .chain(accounts.iter().filter(|row| !yes(&row["active"])).map(|row| {
            (str_val(&row["id"]).to_owned(), str_val(&row[if work { "name" } else { "email" }]).to_owned())
        })).collect::<Vec<_>>();
    let signature = json!(options).to_string();
    if get_attr(&select, "data-options") != signature {
        clear(&select);
        for (key, label) in options {
            let option = el("button", "", label);
            attr(&option, "type", "button");
            attr(&option, "data-preview-account", &key);
            click(&option, move || {
                PREVIEW_ACCOUNT.replace(key.clone());
                close_account_menus();
                focus(&id(picker));
                PANEL.with_borrow_mut(|ui| {
                    ui.credit_pages = [1; 2];
                    id("workbuddy-details").set_scroll_top(0);
                    ui.render(ui.state.clone());
                });
            });
            append(&select, &[option]);
        }
        attr(&select, "data-options", signature);
    }
    for option in all(&format!("#{menu} button")) {
        flag(&option, "aria-pressed", get_attr(&option, "data-preview-account") == selected_id);
    }
    if accounts.iter().all(|row| yes(&row["active"])) {
        close_account_menus();
    }
    hidden(&id(picker), accounts.iter().all(|row| yes(&row["active"])));
    selected
}

fn render_usage_preview(state: &Value) {
    let selected = account_picker(seq(&state["previewAccounts"]), false);
    text("account-title", if selected.is_some() { tr!("Codex 账号") } else { tr!("本机账号") });
    if let Some(row) = selected {
        let preview = &row["preview"];
        if preview.is_null() {
            render_usage(&json!({"account":{"identity":row["email"],"plan":row["plan"],"message":tr!("尚未读取")}}));
        } else {
            let mut preview = preview.clone();
            preview["accountFromStartupCache"] = json!(false);
            render_usage(&preview);
        }
    } else {
        render_usage(state);
    }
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
    text("plan", plan_label(str_val(&account["plan"])));
    let error = i18n::message(fallback(
        str_val(&state["accountError"]),
        str_val(&account["message"]),
    ));
    let error_icon = id("account-error");
    hidden(&error_icon, error.is_empty());
    if !error.is_empty() { attr(&error_icon, "title", &error); }
    if account["status"] != "ready" {
        append(
            &container,
            &[el(
                "p",
                "empty",
                if error.is_empty() { tr!("正在读取额度…") } else { String::new() },
            )],
        );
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
    let resets = id("reset-credits");
    clear(&resets);
    if !account["resetCredits"].is_null() {
        let count = el("strong", "", number(&account["resetCredits"]).to_string());
        append(&resets, &[el("span", "", tr!("可用重置次数：{0}", "").trim_end_matches('：')), count]);
    }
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
    fn render_records(&mut self, state: &Value) {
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
            let stage = tr!(str_val(&record["stageLabel"]));
            if !stage.is_empty() {
                append(&copy, &[el("span", &format!("record-stage {}", badge(record)), stage)]);
            }
            let summary = Some(codex_summary(record, &posts));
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

    fn open_record(&mut self, key: &str) {
        let Some(record) = records(&self.state)
            .iter()
            .find(|r| r["id"] == key)
            .cloned()
        else {
            return;
        };
        self.old_scroll = ov().scroll_top();
        self.record_id = Some(key.into());
        self.render_detail(&record);
        self.show_detail(true);
        id("record-detail-body").set_scroll_top(0);
        focus(&id("record-back"));
    }

    fn render_detail(&self, record: &Value) {
        let posts = record_posts(record);
        text("record-detail-title", str_val(&record["title"]));
        let stage = id("record-detail-stage");
        stage.set_class_name(badge(record));
        let label = tr!(str_val(&record["stageLabel"]));
        set_text(&stage, &label);
        hidden(&stage, label.is_empty());
        text("record-detail-info", info(record, &posts));
        let completed = posts.iter().find(|p| str_val(&p["role"]) == "complete").or_else(|| posts.last());
        let announced = posts.iter().find(|p| str_val(&p["role"]) == "announce").or_else(|| posts.first());
        let facts = id("record-facts");
        let arrival = completed.map(|p| date(&p["at"], true)).unwrap_or_default();
        let first = announced.map(|p| date(&p["at"], true)).unwrap_or_default();
        set_text(&id("record-arrival"), &arrival);
        set_text(&id("record-first-announcement"), &first);
        set_text(&id("record-scope"), if codex_summary(record, &posts).contains("所有付费用户") { "所有付费用户" } else { "" });
        hidden(&facts, arrival.is_empty() && first.is_empty());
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
            let avatar = el("img", "message-avatar", "");
            // Keep the avatar next to the page assets so it resolves both in
            // the development WebView and in the packaged app.
            attr(&avatar, "src", "../runtime/assets/tibo-sottiaux.png");
            attr(&avatar, "alt", "Tibo");
            attr(&avatar, "aria-hidden", "true");
            let author = el("span", "message-author", "Tibo");
            let handle = el("span", "message-handle", "@thsottiaux");
            let role_class = match role { "预告" => "badge pending", "完成" => "badge done", _ => "badge" };
            append(&meta, &[el("strong", role_class, tr!(role)), avatar, author, handle, datetime]);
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
        if let Some(index) = records(&state)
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
                    model_icon(&value.icon_url, value.icon_template, &value.name),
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
        let selected = if self.provider == "workbuddy" {
            account_picker(seq(&state["workbuddyPreviews"]), true)
        } else {
            None
        };
        text("workbuddy-title", if selected.is_some() { tr!("WorkBuddy 账号") } else { tr!("本机账号") });
        let data = selected.map_or(&state["workbuddy"], |row| &row["preview"]);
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
        let error_icon = id("workbuddy-error");
        let workbuddy_error = fallback(str_val(&data["error"]), str_val(&account["message"]));
        hidden(&error_icon, workbuddy_error.is_empty());
        if !workbuddy_error.is_empty() {
            attr(&error_icon, "title", &i18n::message(workbuddy_error));
        }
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
            let balance = el("div", "credit-balance", "");
            append(
                &balance,
                &[
                    el("strong", "", credits(&account["balance"], true)),
                    el("span", "muted", tr!("总剩余积分")),
                ],
            );
            let bar = el("div", "balance-bar", "");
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
                let amount = number(&breakdown[kind]);
                if amount > 0.0 {
                    let part = el("span", "", "");
                    attr(&part, "data-kind", kind);
                    style(&part, "flex-grow", &amount.to_string());
                    append(&bar, &[part]);
                }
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
            append(&usage, &[balance, bar, categories]);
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
        crate::apply_theme(&state["theme"]);
        hide_tip();
        let codex = enabled(&state, "codex");
        let workbuddy = enabled(&state, "workbuddy");
        if !enabled(&state, &self.provider) {
            self.reset_provider();
            let candidate = str_val(&state["provider"]);
            self.provider =
                if matches!(candidate, "codex" | "workbuddy") && enabled(&state, candidate) {
                    candidate
                } else if codex {
                    "codex"
                } else {
                    "workbuddy"
                }
                .into();
            self.revision += 1;
        }
        let feed = codex && option_on(&state["showResetFeed"]);
        let history = option_on(&state["showWorkBuddyHistory"]);
        let work = self.provider == "workbuddy";
        class(&body(), "single-provider", !(codex && workbuddy));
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
        for (provider, parts, active) in [
            ("codex", codex_parts, !work),
            ("workbuddy", work_parts, work),
        ] {
            let summary = id(&format!("{provider}-refresh-summary"));
            set_text(&summary, tr!("自动刷新：{0}", parts.join(" · ")));
            hidden(&summary, !active && !align);
            flag(&summary, "aria-hidden", !active);
        }
        hidden(&id("reset-history"), !feed);
        let scroll = ov().scroll_top();
        let loading = if work {
            yes(&state[if self.period == "models" {
                "models"
            } else {
                "workbuddy"
            }]["loading"])
        } else {
            state["accountLoading"].as_bool().unwrap_or(yes(&state["loading"]))
        };
        hidden(&id("proxy-launch"), work);
        if work { hidden(&id("launch-notice"), true); }
        disabled(&id("refresh"), loading);
        text("refresh-text", tr!(if loading { "读取中…" } else { "刷新" }));
        hidden(&id("codex-content"), work);
        hidden(&id("workbuddy-content"), !work);
        for tab in all("[data-provider]") {
            let provider = get_attr(&tab, "data-provider");
            let enabled = enabled(&state, &provider);
            hidden(&tab, !enabled);
            let active = enabled && provider == self.provider;
            flag(&tab, "aria-selected", active);
            tab.set_tab_index(if active { 0 } else { -1 });
        }
        if work { render_usage(&state); } else { render_usage_preview(&state); }
        if feed {
            self.render_records(&state);
        } else {
            self.record_page = 1;
            clear(&id("records"));
        }
        self.render_workbuddy(&state);
        let detail = if !work && feed {
            records(&state)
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
        PREVIEW_ACCOUNT.replace(String::new());
        close_account_menus();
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
        let groups: Vec<_> = ["codex", "workbuddy"].into_iter()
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
        if !has_class(&body(), "compact-view") && !has_class(&body(), "single-provider") {
            return;
        }
        if has_class(&body(), "single-provider") && !has_class(&body(), "compact-view") {
            let tabs = query(".provider-tabs");
            hidden(&tabs, false);
            let tabs_height = tabs.get_bounding_client_rect().height()
                + numeric_style(&tabs, "margin-top")
                + numeric_style(&tabs, "margin-bottom");
            hidden(&tabs, true);
            send(
                "codex_monitor_fit",
                json!({"provider": self.provider.clone(), "height": WINDOW_HEIGHT - tabs_height}),
            );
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

fn model_icon(url: &str, template: bool, name: &str) -> El {
    if url.is_empty() {
        let initials: String = name.split(|c: char| !c.is_alphanumeric())
            .filter_map(|part| part.chars().next()).take(2).collect();
        let icon = el("span", "model-icon model-icon-fallback", &initials.to_uppercase());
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
    let name = name.to_owned();
    let old = icon.clone();
    on(&icon, "error", move |_| {
        if let Some(parent) = old.parent_node() {
            let _ = parent.replace_child(&model_icon("", false, &name), &old);
        }
    });
    attr(&icon, "src", url);
    icon
}

const PICKERS: [(&str, &str); 2] = [
    ("quota-account-picker", "quota-account-options"),
    ("points-account-picker", "points-account-options"),
];

fn close_account_menus() {
    for (button, menu) in PICKERS {
        flag(&id(button), "aria-expanded", false);
        hidden(&id(menu), true);
    }
}

pub fn start() {
    for (button, menu) in PICKERS {
        click(&id(button), move || {
            let open = id(menu).hidden();
            close_account_menus();
            flag(&id(button), "aria-expanded", open);
            hidden(&id(menu), !open);
        });
    }
    on(&document(), "click", |event| {
        if event_target(&event).is_some_and(|target| PICKERS.iter().all(|(button, menu)| {
            !id(button).contains(Some(&target)) && !id(menu).contains(Some(&target))
        })) {
            close_account_menus();
        }
    });
    on(&document(), "keydown", |event| {
        if key(&event) == "Escape" {
            if let Some((button, _)) = PICKERS.iter().find(|(_, menu)| !id(menu).hidden()) {
                event.prevent_default();
                event.stop_immediate_propagation();
                close_account_menus();
                focus(&id(button));
            }
        }
    });
    on(&window(), "blur", |_| close_account_menus());
    listen("workbuddy-previews", |rows| {
        PANEL.with_borrow_mut(|ui| {
            if ui.state.is_object() {
                ui.state["workbuddyPreviews"] = rows;
                if ui.provider == "workbuddy" {
                    ui.render_workbuddy(&ui.state.clone());
                }
            }
        });
    });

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
    fn launch_result(v: Value) {
        disabled(&id("proxy-launch"), false);
        let msg = str_val(&v["message"]);
        let pid = v["pid"].as_i64();
        hidden(&id("launch-confirm"), pid.is_none());
        attr(&id("launch-confirm"), "data-pid", pid.unwrap_or_default().to_string());
        text("launch-msg", if pid.is_some() { "代理参数不匹配，保存工作后再重启 Codex。" } else { msg });
        hidden(&id("launch-notice"), msg.is_empty() || msg == "代理已配置" || id("proxy-launch").has_attribute("hidden"));
    }
    fn proxy_launch(pid: Option<i64>) {
        hidden(&id("launch-notice"), true);
        disabled(&id("proxy-launch"), true);
        spawn_local(async move {
            match invoke("codex_proxy_launch", json!({"pid":pid})).await {
                Ok(v) if v.is_null() => (),
                Ok(v) => launch_result(v),
                Err(_) => launch_result(json!({"message":"启动失败，请检查代理设置"})),
            }
        });
    }
    listen("panel-launch-result", launch_result);
    click(&id("proxy-launch"), || proxy_launch(None));
    click(&id("launch-confirm"), || {
        if let Ok(pid) = get_attr(&id("launch-confirm"), "data-pid").parse() {
            proxy_launch(Some(pid));
        }
    });
    click(&id("launch-dismiss"), || hidden(&id("launch-notice"), true));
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
                    text("refresh-text", tr!("刷新"));
                }
            }
        });
    });
    listen("codex-monitor-updated", |value| {
        PANEL.with_borrow_mut(|ui| ui.render(value))
    });
    listen("codex-monitor-reset-expanded", |_| {
        PANEL.with_borrow_mut(|ui| {
            ui.reset_provider();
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
