#[path = "client_proxy.rs"]
mod client_proxy;
#[path = "workbuddy_accounts.rs"]
mod workbuddy_accounts;

use crate::dom::*;
use crate::i18n::{self, tr};
use js_sys::Date;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::spawn_local;
use web_sys::{FocusEvent, HtmlDialogElement, HtmlInputElement, Node};

const SOURCES: [&str; 2] = ["codex", "workbuddy"];
const AUTOMATION_SOURCES: [&str; 2] = ["codex", "workbuddy"];
const INTERVALS: [(&str, &str); 6] = [
    ("codex", "codex"),
    ("workbuddy", "workbuddy"),
    ("codexList", "codex"),
    ("workbuddyList", "workbuddy"),
    ("feed", "codex"),
    ("models", "workbuddy"),
];
const PAGES: [(&str, &str, &str); 4] = [
    (
        "general",
        "显示与启动",
        "选择要在速览和菜单栏中展示的信息。",
    ),
    ("network", "刷新与网络", "安排各项数据的更新频率与连接方式。"),
    ("codex-accounts", "账号管理", "添加、切换账号，管理各账号的自动任务。"),
    ("about", "关于", "Codex 与 WorkBuddy 的菜单栏额度助手。"),
];
const SHORT_DATE: [(&str, &str); 5] = [
    ("month", "2-digit"),
    ("day", "2-digit"),
    ("hour", "2-digit"),
    ("minute", "2-digit"),
    ("hour12", "false"),
];

struct Settings {
    page: String,
    saved_sources: Value,
    committed: Value,
    account_config: Value,
    edits: HashMap<&'static str, u64>,
    closing: bool,
    pending_saves: usize,
    action: Value,
    wake: Value,
    busy: bool,
    account: Option<String>,
    account_loaded: bool,
    generation: u32,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            page: String::new(),
            saved_sources: json!({"codex":true,"workbuddy":true}),
            committed: Value::Null,
            account_config: Value::Null,
            edits: HashMap::new(),
            closing: false,
            pending_saves: 0,
            action: json!({}),
            wake: json!({}),
            busy: false,
            account: None,
            account_loaded: false,
            generation: 0,
        }
    }
}
thread_local! {
    static SETTINGS: RefCell<Settings> = RefCell::new(Settings::default());
    static POINTER_INPUT: Cell<bool> = const { Cell::new(false) };
}

fn pages() -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    PAGES.into_iter()
}
fn set_check(name: &str, value: bool) {
    check(&id(name), value);
}
fn is_checked(name: &str) -> bool {
    checked(&id(name))
}
fn message_dialog() -> HtmlDialogElement {
    id("settings-message").unchecked_into()
}

fn show_message(message: impl AsRef<str>) {
    SETTINGS.with_borrow_mut(|settings| settings.closing = false);
    let dialog = message_dialog();
    if dialog.open()
        && id("settings-message-text").text_content().as_deref() == Some(message.as_ref())
    {
        return;
    }
    text("settings-message-text", message);
    if !dialog.open() {
        let dismiss = id("dismiss-settings-message");
        if POINTER_INPUT.with(Cell::get) {
            class(&dismiss, "initial-pointer-focus", true);
        } else {
            class(&dismiss, "initial-pointer-focus", false);
        }
        let _ = dialog.show_modal();
    }
}

fn mark_edit(field: &'static str) -> u64 {
    SETTINGS.with_borrow_mut(|settings| {
        let edit = settings.edits.entry(field).or_default();
        *edit += 1;
        *edit
    })
}
fn close_when_saved() {
    let close = SETTINGS.with_borrow_mut(|settings| {
        settings.pending_saves == 0 && std::mem::take(&mut settings.closing)
    });
    if close {
        send("meternest_settings_close", json!({}));
    }
}

fn begin_save(field: &'static str) -> u64 {
    SETTINGS.with_borrow_mut(|settings| settings.pending_saves += 1);
    mark_edit(field)
}

fn finish_save() {
    SETTINGS.with_borrow_mut(|settings| settings.pending_saves -= 1);
    close_when_saved();
}

fn error(error: &JsValue) -> String {
    i18n::message(
        &error
            .as_string()
            .or_else(|| prop(error, "message").as_string())
            .unwrap_or_else(|| tr!("操作未完成，请重试")),
    )
}

#[derive(Clone, Copy)]
struct Dropdown(&'static str);
impl Dropdown {
    fn button(self) -> El {
        id(self.0)
    }
    fn list(self) -> El {
        id(&format!("{}-options", self.0))
    }
    fn container(self) -> El {
        id(&format!("{}-select", self.0))
    }
    fn options(self) -> Vec<El> {
        children(&self.list(), "[role=option]")
    }

    fn setting(self, selected: &str) {
        let options = self.options();
        let chosen = options
            .iter()
            .find(|option| get_attr(option, "data-value") == selected)
            .unwrap_or(&options[0]);
        set_value(&self.button(), &get_attr(chosen, "data-value"));
        let label = chosen
            .first_element_child()
            .and_then(|el| el.text_content())
            .unwrap_or_default();
        text(&format!("{}-text", self.0), label);
        for option in &options {
            flag(option, "aria-selected", option.is_same_node(Some(chosen)));
        }
    }

    fn close(self, restore: bool) {
        hidden(&self.list(), true);
        flag(&self.button(), "aria-expanded", false);
        if restore {
            let _ = self.button().focus();
        }
    }

    fn open(self, index: Option<usize>) {
        let options = self.options();
        let index = index
            .or_else(|| {
                options
                    .iter()
                    .position(|option| get_attr(option, "data-value") == value(&self.button()))
            })
            .unwrap_or(0);
        hidden(&self.list(), false);
        flag(&self.button(), "aria-expanded", true);
        if let Some(option) = options.get(index) {
            let _ = option.focus();
        }
    }

    fn init(self) {
        click(&self.button(), move || {
            if self.list().hidden() {
                self.open(None);
            } else {
                self.close(true);
            }
        });
        for option in self.options() {
            let next = get_attr(&option, "data-value");
            click(&option, move || {
                let changed = value(&self.button()) != next;
                self.setting(&next);
                self.close(true);
                if changed {
                    if self.0 == "mode" {
                        disabled(&id("proxy"), next == "direct");
                        commit_network();
                    } else {
                        save_setting("language", json!({"language":next}));
                    }
                }
            });
        }
        on(&self.container(), "keydown", move |event| {
            let options = self.options();
            let index = document().active_element().and_then(|active| {
                options
                    .iter()
                    .position(|option| option.is_same_node(Some(&active)))
            });
            let open = !self.list().hidden();
            match key(&event).as_str() {
                "Escape" if open => {
                    event.prevent_default();
                    event.stop_propagation();
                    self.close(true);
                }
                "Tab" if open => self.close(true),
                key @ ("ArrowUp" | "ArrowDown" | "Home" | "End") => {
                    event.prevent_default();
                    let n = options.len();
                    let next = match key {
                        "Home" => Some(0),
                        "End" => Some(n - 1),
                        _ if !open => None,
                        "ArrowDown" => Some(index.map_or(0, |i| (i + 1) % n)),
                        _ => Some(index.map_or(n - 2, |i| (i + n - 1) % n)),
                    };
                    self.open(next);
                }
                "Enter" | " " if index.is_some() => {
                    event.prevent_default();
                    options[index.unwrap()].click();
                }
                _ => {}
            }
        });
        on(&document(), "pointerdown", move |event| {
            if event_target(&event).is_none_or(|target| !self.container().contains(Some(&target))) {
                self.close(false);
            }
        });
        on(&self.container(), "focusout", move |event| {
            let next = event
                .dyn_ref::<FocusEvent>()
                .and_then(FocusEvent::related_target)
                .and_then(|target| target.dyn_into::<Node>().ok());
            if next.is_none_or(|target| !self.container().contains(Some(&target))) {
                self.close(false);
            }
        });
    }
}

const LANGUAGE: Dropdown = Dropdown("language");
const NETWORK: Dropdown = Dropdown("mode");

fn source(provider: &str) -> bool {
    is_checked(&format!("source-{provider}"))
}
fn sources() -> Value {
    json!({"codex":source("codex"),"workbuddy":source("workbuddy")})
}

fn sync_sources() {
    workbuddy_accounts::sync_sources();
    let radios = all("input[name=tray-source]");
    for radio in &radios {
        disabled(radio, !source(&value(radio)));
    }
    if !radios.iter().any(|el| checked(el) && !is_disabled(el)) {
        if let Some(radio) = radios.iter().find(|el| !is_disabled(el)) {
            check(radio, true);
        }
    }
    let tray_available = source("codex") || source("workbuddy");
    disabled(&id("tray-value"), !tray_available);
    disabled(
        &id("tray-source"),
        !tray_available || !is_checked("tray-value"),
    );
    disabled(&id("show-reset-feed"), !source("codex"));
    disabled(&id("show-workbuddy-history"), !source("workbuddy"));
    for (name, provider) in INTERVALS {
        disabled(
            &id(&format!("refresh-{name}")),
            !source(provider)
                || name == "feed" && !is_checked("show-reset-feed")
                || name == "models" && !is_checked("show-workbuddy-history"),
        );
    }
}

fn select_tab(name: &str) {
    client_proxy::dialog().close();
    let Some((_, title, summary)) = pages().find(|(page, _, _)| *page == name) else {
        return;
    };
    SETTINGS.with_borrow_mut(|settings| {
        settings.page = name.into();
        settings.generation = settings.generation.wrapping_add(1);
        settings.account = None;
        settings.account_loaded = false;
    });
    hidden(&id("codex-automation-settings"), true);
    hidden(&id("automation-settings"), true);
    hidden(&id("workbuddy-task-settings"), true);
    workbuddy_accounts::leave_task();
    LANGUAGE.close(false);
    NETWORK.close(false);
    for (page, _, _) in pages() {
        let selected = page == name;
        hidden(&id(&format!("{page}-settings")), !selected);
        if page == "codex-accounts" { continue; }
        let tab = id(&format!("tab-{page}"));
        flag(&tab, "aria-selected", selected);
        tab.set_tab_index(if selected { 0 } else { -1 });
    }
    crate::accounts::close_menu(false);
    if name == "codex-accounts" {
        workbuddy_accounts::refresh_selected();
    }
    text("page-title", tr!(title));
    text("page-description", tr!(summary));

}

fn render(value: &Value) {
    crate::apply_theme(&value["theme"]);
    i18n::set(value["locale"].clone());
    LANGUAGE.setting(str_val(&value["language"]));
    set_check("show-reset-feed", option_on(&value["showResetFeed"]));
    set_check(
        "show-workbuddy-history",
        option_on(&value["showWorkBuddyHistory"]),
    );
    for provider in SOURCES {
        set_check(
            &format!("source-{provider}"),
            option_on(&value["enabledProviders"][provider]),
        );
    }
    set_check("lock-display", yes(&value["keepDisplayOnLock"]));
    set_check("startup", yes(&value["openAtLogin"]));
    disabled(&id("startup"), !yes(&value["startupSupported"]));
    text(
        "startup-hint",
        tr!(if yes(&value["startupSupported"]) {
            "登录后自动启动，首次查询延迟 10 秒"
        } else {
            "请先安装正式应用，再开启登录启动。"
        }),
    );
    let mode = str_val(&value["networkMode"]);
    NETWORK.setting(mode);
    set_value(&id("proxy"), str_val(&value["proxyUrl"]));
    disabled(&id("proxy"), mode == "direct");
    set_check("tray-value", yes(&value["showTrayValue"]));
    for radio in all("input[name=tray-source]") {
        check(
            &radio,
            crate::dom::value(&radio) == str_val(&value["trayValueSource"]),
        );
    }
    sync_sources();
    for (name, _) in INTERVALS {
        set_value(
            &id(&format!("refresh-{name}")),
            &value["refreshMinutes"][name]
                .as_u64()
                .unwrap_or(1)
                .to_string(),
        );
    }
    let version = str_val(&value["version"]);
    text("version", format!("MeterNest {version}"));
    text("about-version", tr!("版本 {0}", version));
    SETTINGS.with_borrow_mut(|settings| {
        settings.committed = value.clone();
        settings.render_automation(value);
    });
    let page = SETTINGS.with_borrow(|settings| {
        fallback(&settings.page, str_val(&value["initialPage"])).to_owned()
    });
    select_tab(if pages().any(|(name, _, _)| name == page) {
        &page
    } else {
        "general"
    });
}

fn add_time(time: &str) {
    let times = id("warmup-times");
    if times.child_element_count() >= 12 {
        return;
    }
    let chip = el("div", "time-chip", "");
    let parts = time.split_once(':').unwrap_or(("09", "00"));
    for (index, part) in [parts.0, parts.1].into_iter().enumerate() {
        if index == 1 {
            let _ = chip.append_child(&document().create_text_node(":"));
        }
        let input = el("input", "", "");
        for (name, val) in [
            ("type", "text"),
            ("inputmode", "numeric"),
            ("maxlength", "2"),
        ] {
            attr(&input, name, val);
        }
        attr(
            &input,
            "aria-label",
            tr!(if index == 1 { "分钟" } else { "小时" }),
        );
        set_value(&input, part);
        let target: HtmlInputElement = input.clone().unchecked_into();
        on(&input, "focus", {
            let target = target.clone();
            move |_| target.select()
        });
        let edited = Rc::new(Cell::new(false));
        on(&input, "input", {
            let target = target.clone();
            let edited = edited.clone();
            move |_| {
                let text: String = target
                    .value()
                    .chars()
                    .filter(char::is_ascii_digit)
                    .take(2)
                    .collect();
                target.set_value(&text);
                edited.set(true);
                mark_edit("warmup-times");
            }
        });
        let maximum = if index == 1 { 59 } else { 23 };
        on(&input, "blur", {
            let target = target.clone();
            let edited = edited.clone();
            move |_| {
                if let Ok(n) = target.value().parse::<i32>() {
                    if n <= maximum {
                        target.set_value(&format!("{n:02}"));
                    }
                }
                if edited.replace(false) && !target.disabled() {
                    commit_times();
                }
            }
        });
        on(&input, "keydown", move |event| match key(&event).as_str() {
            key @ ("ArrowUp" | "ArrowDown") => {
                event.prevent_default();
                let delta = if key == "ArrowUp" { 1 } else { -1 };
                let n =
                    (target.value().parse::<i32>().unwrap_or(0) + delta).rem_euclid(maximum + 1);
                target.set_value(&format!("{n:02}"));
                edited.set(true);
                mark_edit("warmup-times");
                target.select();
            }
            "Enter" => {
                event.prevent_default();
                let _ = target.blur();
            }
            _ => {}
        });
        append(&chip, &[input]);
    }
    let remove = el("button", "", "×");
    attr(&remove, "type", "button");
    attr(&remove, "aria-label", tr!("移除此时间"));
    let row = chip.clone();
    click(&remove, move || {
        row.remove();
        SETTINGS.with_borrow(Settings::sync_automation);
        commit_times();
    });
    append(&chip, &[remove]);
    append(&times, &[chip]);
}

fn time_values() -> Option<Vec<String>> {
    children(&id("warmup-times"), ".time-chip")
        .iter()
        .map(|chip| {
            children(chip, "input")
                .iter()
                .map(|input| {
                    let raw = value(input);
                    if raw.is_empty() || raw.len() > 2 || !raw.bytes().all(|b| b.is_ascii_digit()) {
                        return None;
                    }
                    raw.parse::<u32>().ok().map(|number| format!("{number:02}"))
                })
                .collect::<Option<Vec<_>>>()
                .map(|parts| parts.join(":"))
        })
        .collect()
}

fn checked_times(require_one: bool) -> Result<Vec<String>, String> {
    let times = time_values().ok_or_else(|| tr!("请填写完整的小时和分钟。"))?;
    if times.iter().any(|time| {
        time.split_once(':').is_none_or(|(h, m)| {
            h.parse::<u32>().unwrap_or(24) >= 24 || m.parse::<u32>().unwrap_or(60) >= 60
        })
    }) || times.iter().collect::<HashSet<_>>().len() != times.len()
        || require_one && times.is_empty()
    {
        return Err(tr!("请填写有效、不重复的时间；每日定时至少保留一个时间。"));
    }
    Ok(times)
}

// Called after checked_times has validated each HH:mm input in display order.
fn next_warmup_time(times: &[String]) -> Option<String> {
    let start = match times.last() {
        Some(last) => {
            let (hour, minute) = last.split_once(':')?;
            hour.parse::<usize>().ok()? * 60 + minute.parse::<usize>().ok()? + 5 * 60 + 2
        }
        None => 9 * 60,
    };
    (start..=start + times.len())
        .map(|m| format!("{:02}:{:02}", m / 60 % 24, m % 60))
        .find(|time| !times.contains(time))
}

#[test]
fn warmup_time_follows_last_input_across_midnight() {
    for (times, expected) in [
        (vec![], "09:00"),
        (vec!["06:00"], "11:02"),
        (vec!["06:00", "11:02", "16:05", "21:06"], "02:08"),
        (vec!["21:06", "02:08"], "07:10"),
        (vec!["18:58"], "00:00"),
        (vec!["00:00", "18:58"], "00:01"),
    ] {
        let inputs = times.into_iter().map(String::from).collect::<Vec<_>>();
        assert_eq!(next_warmup_time(&inputs).as_deref(), Some(expected));
    }
}

fn commit_times() {
    if !SETTINGS.with_borrow(|settings| settings.account_loaded) {
        return;
    }
    match checked_times(is_checked("codex-daily")) {
        Ok(times) => {
            flag(&id("warmup-times"), "aria-invalid", false);
            save_account_setting("warmup-times", json!({"times":times}));
        }
        Err(message) => {
            flag(&id("warmup-times"), "aria-invalid", true);
            show_message(message);
        }
    }
}

const CODEX_OPTIONS: [(&str, &str); 4] = [
    ("codex-notify", "notify"),
    ("codex-wake", "wake"),
    ("codex-reset", "onReset"),
    ("codex-daily", "daily"),
];

impl Settings {
    fn render_wake(&mut self, state: Value) {
        self.wake = state;
        let state = &self.wake;
        let installed = yes(&state["installed"]);
        let available = yes(&state["available"]);
        text(
            "manage-wake",
            tr!(if installed {
                "移除组件"
            } else {
                "授权安装"
            }),
        );
        disabled(&id("manage-wake"), self.busy || !available);
        let failure = str_val(&state["error"]);
        let message = if !failure.is_empty() {
            i18n::message(failure)
        } else if !available {
            tr!("正式安装的应用中可授权使用")
        } else if !installed {
            tr!("尚未授权；仅在点击授权时请求管理员权限")
        } else if state["outcome"] == "error" {
            tr!("系统未能登记唤醒计划，请检查电源设置")
        } else if !state["scheduledAt"].is_null() && number(&state["scheduledAt"]) != 0.0
            || !str_val(&state["scheduledAt"]).is_empty()
        {
            tr!(
                "已安排唤醒 {0}",
                i18n::date_format(parse_date(&state["scheduledAt"]), &SHORT_DATE[..4])
            )
        } else {
            tr!("组件已安装；启用开关后生效")
        };
        text("wake-status", message);
    }

    fn render_automation(&mut self, state: &Value) {
        self.saved_sources = state["enabledProviders"].clone();
        let workbuddy = &state["automation"]["workbuddy"];
        set_check("workbuddy-notify", yes(&workbuddy["notify"]));
        set_check("workbuddy-daily", yes(&workbuddy["daily"]));
        self.render_wake(state["wakeState"].clone());
        self.render_actions(
            state
                .get("automationState")
                .cloned()
                .unwrap_or_else(|| self.action.clone()),
        );
    }

    fn sync_automation(&self) {
        let codex = source("codex");
        let supported = option_on(&self.action["codex"]["windowSupported"]);
        disabled(&id("codex-reset"), !codex || !supported);
        if !supported {
            set_check("codex-reset", false);
        }
        disabled(&id("codex-daily"), !codex);
        let wake_usable = supported || is_checked("codex-daily");
        if !wake_usable {
            set_check("codex-wake", false);
        }
        disabled(
            &id("codex-wake"),
            !codex || !wake_usable || !yes(&self.wake["installed"]) && !is_checked("codex-wake"),
        );
        disabled(&id("workbuddy-daily"), !source("workbuddy"));
        let times = id("warmup-times");
        for child in children(&times, "input,button") {
            disabled(&child, !codex);
        }
        disabled(&id("add-time"), !codex || times.child_element_count() >= 12);
        for p in AUTOMATION_SOURCES {
            disabled(
                &id(&format!("run-{p}")),
                !yes(&self.saved_sources[p])
                    || !source(p)
                    || yes(&self.action[p]["running"])
                    || (p == "codex" && yes(&self.action[p]["checking"])),
            );
        }
    }

    fn render_global_actions(&mut self, mut value: Value) {
        if self.account.is_some() {
            value["codex"] = self.action["codex"].clone();
        }
        self.render_actions(value);
    }

    fn render_actions(&mut self, value: Value) {
        self.action = value;
        if self.action["wake"].is_object() {
            self.render_wake(self.action["wake"].clone());
        }
        for p in AUTOMATION_SOURCES {
            let state = &self.action[p];
            let running = yes(&state["running"]);
            let paused = yes(&state["paused"]);
            let checking = yes(&state["checking"]);
            let outcome = str_val(&state["outcome"]);
            let message = str_val(&state["message"]);
            let mut line = if running {
                tr!(if p == "codex" {
                    "正在预热…"
                } else {
                    "正在签到…"
                })
            } else if checking {
                tr!("正在检查…")
            } else if paused {
                tr!("来源已隐藏，任务暂停")
            } else {
                i18n::message(fallback(message, outcome_label(outcome)))
            };
            if outcome == "error" && !running && !paused && !checking {
                if number(&state["retryAt"]) > Date::now() {
                    line.push_str(&tr!(
                        " · 将于 {0} 重试",
                        i18n::date_format(
                            parse_date(&state["retryAt"]),
                            &[
                                ("hour", "2-digit"),
                                ("minute", "2-digit"),
                                ("hour12", "false")
                            ]
                        )
                    ));
                } else if yes(&state["retryStopped"]) {
                    line.push_str(&tr!(" · 已达到自动重试次数上限"));
                }
            }
            if !running && !paused && message.is_empty() && matches!(outcome, "claimed" | "done") {
                if let Some(credit) = state["credit"].as_f64() {
                    line.push_str(&tr!(" · +{0} 积分", credit));
                }
            }
            if p == "codex" {
                text("run-codex", if state["pendingWindow"] == true { tr!("重新预热") } else { tr!("预热") });
                text(
                    "codex-window-hint",
                    if option_on(&state["windowSupported"]) {
                        tr!("5 小时窗口到期 5 秒后检查；周恢复独立检查")
                    } else {
                        window_support(state)
                    },
                );
                for (node, field, empty) in [
                    (
                        "codex-previous-recovery",
                        "previousWarmupCompletedAt",
                        "无历史记录",
                    ),
                    ("codex-last-success", "warmupCompletedAt", "尚无完成记录"),
                    ("codex-next-recovery", "nextQuotaRecoveryAt", "待额度更新"),
                ] {
                    if field == "nextQuotaRecoveryAt" && state["pendingWindow"] == true {
                        text(node, tr!("5小时窗口待确认"));
                        continue;
                    }
                    let time = number(&state[field]);
                    text(
                        node,
                        if time > 0.0 {
                            i18n::date_format(
                                time,
                                &[
                                    ("timeZone", "Asia/Shanghai"),
                                    ("month", "2-digit"),
                                    ("day", "2-digit"),
                                    ("hour", "2-digit"),
                                    ("minute", "2-digit"),
                                    ("second", "2-digit"),
                                    ("hourCycle", "h23"),
                                ],
                            )
                        } else {
                            tr!(empty)
                        },
                    );
                }
            } else if !running && !paused && !state["at"].is_null() {
                let prefix = if state["trigger"] == "status" {
                    tr!("查询于 ")
                } else {
                    String::new()
                };
                line.push_str(&format!(
                    " · {prefix}{}",
                    i18n::date_format(parse_date(&state["at"]), &SHORT_DATE)
                ));
            }
            text(&format!("{p}-action-status"), line);
        }
        self.sync_automation();
    }
}

fn window_support(state: &Value) -> String {
    let minutes = number(&state["windowDurationMinutes"]);
    if minutes == 0.0 {
        return tr!("未读取到 5 小时或每周额度窗口，当前套餐不支持窗口到期预热。");
    }
    let (divisor, label) = [
        (10080.0, "{0} 周"),
        (1440.0, "{0} 天"),
        (60.0, "{0} 小时"),
        (1.0, "{0} 分钟"),
    ]
    .into_iter()
    .find(|(n, _)| minutes % n == 0.0)
    .unwrap_or((1.0, "{0} 分钟"));
    tr!(
        "当前套餐仅提供 {0} 额度窗口，不支持窗口到期预热。",
        tr!(label, minutes / divisor)
    )
}

fn outcome_label(outcome: &str) -> &'static str {
    match outcome {
        "error" => "执行失败，请重试",
        "pending" => "今日尚未签到",
        "confirmed" => "预热成功",
        "sent" => "预热请求已完成",
        "skipped" => "当前窗口已开始，已跳过预热",
        "claimed" => "签到成功",
        "done" => "今天已经签到",
        "inactive" => "当前没有可参加的签到活动",
        "ineligible" => "当前账号不符合签到条件",
        "own-app" => "请在 WorkBuddy 客户端完成签到",
        "uncertain" => "请求结果未确认，本次不自动重试",
        _ => "尚未执行",
    }
}

const GENERAL_SWITCHES: [(&str, &str); 5] = [
    ("lock-display", "keepDisplayOnLock"),
    ("show-reset-feed", "showResetFeed"),
    ("show-workbuddy-history", "showWorkBuddyHistory"),
    ("tray-value", "showTrayValue"),
    ("startup", "openAtLogin"),
];
const WORKBUDDY_OPTIONS: [(&str, &str); 2] =
    [("workbuddy-notify", "notify"), ("workbuddy-daily", "daily")];

fn commit_interval(field: &'static str, provider: &str) {
    let input = id(field);
    if is_disabled(&input) {
        return;
    }
    let raw = value(&input);
    let raw = raw.trim();
    let minutes = raw
        .parse::<u64>()
        .ok()
        .filter(|n| (1..=9_007_199_254_740_991).contains(n));
    if let Some(minutes) = minutes.filter(|_| raw.bytes().all(|b| b.is_ascii_digit())) {
        flag(&input, "aria-invalid", false);
        save_setting(field, json!({"refreshMinutes":{provider:minutes}}));
    } else {
        flag(&input, "aria-invalid", true);
        show_message(tr!("刷新间隔必须是不小于 1 的正整数（分钟）"));
    }
}

fn commit_network() {
    let mode = value(&NETWORK.button());
    let patch = if mode == "direct" {
        flag(&id("proxy"), "aria-invalid", false);
        json!({"networkMode":mode})
    } else {
        json!({"networkMode":mode,"proxyUrl":value(&id("proxy"))})
    };
    save_setting("proxy", patch);
}

fn authorize_notifications() {
    spawn_local(async {
        match invoke("meternest_notification_authorize", json!({})).await {
            Ok(value) if yes(&value) => {}
            Ok(_) => show_message(tr!("已保存，请在系统设置中允许 MeterNest 通知")),
            Err(failure) => show_message(error(&failure)),
        }
    });
}

fn restore_general(field: &str, saved: &Value) {
    if let Some((_, key)) = GENERAL_SWITCHES.iter().find(|(name, _)| *name == field) {
        set_check(field, yes(&saved[*key]));
    } else if let Some((_, key)) = WORKBUDDY_OPTIONS.iter().find(|(name, _)| *name == field) {
        set_check(field, yes(&saved["automation"]["workbuddy"][*key]));
    } else {
        match field {
            "theme" => crate::apply_theme(&saved["theme"]),
            "language" => LANGUAGE.setting(str_val(&saved["language"])),
            "sources" => {
                for provider in SOURCES {
                    set_check(
                        &format!("source-{provider}"),
                        yes(&saved["enabledProviders"][provider]),
                    );
                }
            }
            "tray-source" => {
                for radio in all("input[name=tray-source]") {
                    check(&radio, value(&radio) == str_val(&saved["trayValueSource"]));
                }
            }
            "proxy" if value(&NETWORK.button()) == "direct" => {
                let mode = str_val(&saved["networkMode"]);
                NETWORK.setting(mode);
                disabled(&id("proxy"), mode == "direct");
            }
            "proxy" => flag(&id("proxy"), "aria-invalid", true),
            _ => {}
        }
    }
    sync_sources();
    SETTINGS.with_borrow(Settings::sync_automation);
}

fn save_setting(field: &'static str, patch: Value) {
    if SETTINGS.with_borrow(|settings| settings.committed.is_null()) {
        return;
    }
    let edit = begin_save(field);
    let notify = field == "workbuddy-notify" && patch["workbuddy"]["notify"] == true;
    spawn_local(async move {
        match invoke("meternest_settings_save", json!({"value":patch})).await {
            Ok(saved) => {
                let latest = SETTINGS.with_borrow_mut(|settings| {
                    settings.committed = saved.clone();
                    settings.saved_sources = saved["enabledProviders"].clone();
                    settings.sync_automation();
                    settings.edits.get(field) == Some(&edit)
                });
                if !latest {
                    finish_save();
                    return;
                }
                if field == "theme" {
                    crate::apply_theme(&saved["theme"]);
                } else if field == "language" {
                    i18n::set(saved["locale"].clone());
                    LANGUAGE.setting(str_val(&saved["language"]));
                    NETWORK.setting(&value(&NETWORK.button()));
                    update_heading();
                    SETTINGS.with_borrow_mut(|settings| {
                        settings.render_actions(settings.action.clone())
                    });
                } else if let Some(provider) = field.strip_prefix("refresh-") {
                    set_value(&id(field), &saved["refreshMinutes"][provider].to_string());
                } else if field == "proxy" && saved["networkMode"] == "proxy" {
                    flag(&id("proxy"), "aria-invalid", false);
                    set_value(&id("proxy"), str_val(&saved["proxyUrl"]));
                }
                if notify {
                    authorize_notifications();
                }
            }
            Err(failure) => {
                let saved = SETTINGS.with_borrow(|settings| {
                    (settings.edits.get(field) == Some(&edit)).then(|| settings.committed.clone())
                });
                if let Some(saved) = saved {
                    restore_general(field, &saved);
                    show_message(error(&failure));
                }
            }
        }
        finish_save();
    });
}

fn update_heading() {
    SETTINGS.with_borrow(|settings| {
        if settings.account.is_some() {
            text("page-title", tr!("Codex 预热"));
        } else if let Some((_, title, description)) =
            pages().find(|(page, _, _)| *page == settings.page)
        {
            text("page-title", tr!(title));
            text("page-description", tr!(description));
        }
    });
}

fn save_account_setting(field: &'static str, patch: Value) {
    let selected = SETTINGS.with_borrow(|settings| {
        settings
            .account
            .clone()
            .filter(|_| settings.account_loaded)
            .map(|account| (account, settings.generation))
    });
    let Some((account, generation)) = selected else {
        return;
    };
    let edit = begin_save(field);
    let notify = field == "codex-notify" && patch["notify"] == true;
    spawn_local(async move {
        let result = invoke(
            "meternest_account_automation",
            json!({
                "id":account, "action":"save", "value":patch
            }),
        )
        .await;
        let (same_view, latest) = SETTINGS.with_borrow(|settings| {
            (
                settings.generation == generation,
                settings.edits.get(field) == Some(&edit),
            )
        });
        match result {
            Ok(result) => {
                SETTINGS.with_borrow_mut(|settings| {
                    if settings.generation == generation {
                        settings.account_config = result["config"].clone();
                        settings.sync_automation();
                    }
                });
                if notify && latest {
                    authorize_notifications();
                }
            }
            Err(failure) if latest => {
                if same_view {
                    if let Some((_, key)) = CODEX_OPTIONS.iter().find(|(name, _)| *name == field) {
                        let saved =
                            SETTINGS.with_borrow(|settings| yes(&settings.account_config[*key]));
                        set_check(field, saved);
                        SETTINGS.with_borrow(Settings::sync_automation);
                    }
                }
                show_message(error(&failure));
            }
            Err(_) => {}
        }
        finish_save();
    });
}

pub fn open_account_automation(account: String) {
    crate::accounts::close_menu(false);
    SETTINGS.with_borrow_mut(|settings| {
        settings.generation = settings.generation.wrapping_add(1);
        settings.account = Some(account.clone());
        settings.account_loaded = false;
    });
    hidden(&id("codex-accounts-settings"), true);
    hidden(&id("codex-automation-settings"), false);
    text("page-title", tr!("Codex 预热"));
    text("page-description", "");
    focus(&id("back-to-codex-accounts"));
    account_action(account, "read");
}

fn account_action(account: String, action: &'static str) {
    let generation = SETTINGS.with_borrow(|settings| settings.generation);
    if action == "read" {
        hidden(&query("#codex-automation-settings .automation-card"), true);
    } else {
        disabled(&id("run-codex"), true);
        text("codex-action-status", tr!("正在检查…"));
    }
    spawn_local(async move {
        let result = invoke(
            "meternest_account_automation",
            json!({"id":account,"action":action}),
        )
        .await;
        let mut failure = None;
        SETTINGS.with_borrow_mut(|settings| {
            if generation != settings.generation {
                return;
            }
            match result {
                Ok(result) => {
                    settings.account_loaded = true;
                    text("page-description", str_val(&result["email"]));
                    if action == "read" {
                        settings.account_config = result["config"].clone();
                        for (node, field) in CODEX_OPTIONS {
                            set_check(node, yes(&settings.account_config[field]));
                        }
                        clear(&id("warmup-times"));
                        flag(&id("warmup-times"), "aria-invalid", false);
                        for time in seq(&settings.account_config["times"]) {
                            add_time(str_val(time));
                        }
                        hidden(&query("#codex-automation-settings .automation-card"), false);
                    }
                    let mut actions = settings.action.clone();
                    actions["codex"] = result["state"].clone();
                    actions["wake"] = result["wake"].clone();
                    settings.render_actions(actions);
                }
                Err(err) => {
                    failure = Some(error(&err));
                    settings.sync_automation();
                }
            }
        });
        if let Some(failure) = failure {
            show_message(failure);
        }
    });
}

fn bind_input(field: &'static str, commit: impl Fn() + 'static) {
    let input = id(field);
    let edited = Rc::new(Cell::new(false));
    on(&input, "input", {
        let edited = edited.clone();
        move |_| {
            edited.set(true);
            mark_edit(field);
            flag(&id(field), "aria-invalid", false);
        }
    });
    on(&input, "blur", move |_| {
        if edited.replace(false) {
            commit();
        }
    });
    on(&input, "keydown", move |event| {
        if key(&event) == "Enter" {
            event.prevent_default();
            let _ = id(field).blur();
        }
    });
}

pub fn start() {
    client_proxy::start();
    on(&document(), "pointerdown", |_| {
        POINTER_INPUT.with(|input| input.set(true));
    });
    on(&document(), "keydown", |_| {
        POINTER_INPUT.with(|input| input.set(false));
        class(&id("dismiss-settings-message"), "initial-pointer-focus", false);
    });
    crate::accounts::start();
    workbuddy_accounts::start();
    click(&id("back-to-codex-accounts"), || {
        select_tab("codex-accounts");
        focus(&id(if source("workbuddy") { "accounts-codex" } else { "tab-accounts" }));
    });
    listen("meternest-account-automation-updated", |value| {
        SETTINGS.with_borrow_mut(|settings| {
            if settings.account_loaded && settings.account.as_deref() == value["id"].as_str() {
                let mut actions = settings.action.clone();
                actions["codex"] = value["state"].clone();
                settings.render_actions(actions);
            }
        });
    });
    LANGUAGE.init();
    for button in all("[data-theme-choice]") {
        let Some(theme) = button.get_attribute("data-theme-choice") else { continue };
        click(&button, move || save_setting("theme", json!({"theme":theme})));
    }
    NETWORK.init();
    for (page, _, _) in pages().filter(|(name, _, _)| *name != "codex-accounts") {
        let tab = id(&format!("tab-{page}"));
        click(&tab, move || select_tab(page));
        on(&tab, "keydown", move |event| {
            let value = key(&event);
            if !matches!(
                value.as_str(),
                "Home" | "End" | "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight"
            ) {
                return;
            }
            event.prevent_default();
            let names: Vec<_> = pages().map(|(p, _, _)| p).filter(|p| *p != "codex-accounts").collect();
            let index = names.iter().position(|p| *p == page).unwrap_or(0);
            let next = match value.as_str() {
                "Home" => 0,
                "End" => names.len() - 1,
                "ArrowUp" | "ArrowLeft" => (index + names.len() - 1) % names.len(),
                _ => (index + 1) % names.len(),
            };
            select_tab(names[next]);
            let _ = id(&format!("tab-{}", names[next])).focus();
        });
    }
    listen("meternest-settings-closing", |_| {
        SETTINGS.with_borrow_mut(|settings| settings.closing = true);
        if let Some(input) = document()
            .active_element()
            .and_then(|el| el.dyn_into::<HtmlInputElement>().ok())
        {
            let _ = input.blur();
        }
        close_when_saved();
    });
    click(&id("dismiss-settings-message"), || message_dialog().close());
    for provider in SOURCES {
        on(&id(&format!("source-{provider}")), "change", move |_| {
            if !SOURCES.into_iter().any(source) {
                set_check(&format!("source-{provider}"), true);
                show_message(tr!("至少保留一个显示来源"));
                return;
            }
            sync_sources();
            SETTINGS.with_borrow(Settings::sync_automation);
            save_setting("sources", json!({"enabledProviders":sources()}));
        });
    }
    for (field, key) in GENERAL_SWITCHES {
        on(&id(field), "change", move |_| {
            sync_sources();
            save_setting(field, json!({key:is_checked(field)}));
        });
    }
    for radio in all("input[name=tray-source]") {
        let provider = value(&radio);
        on(&radio, "change", move |_| {
            save_setting("tray-source", json!({"trayValueSource":provider}))
        });
    }
    for (field, key) in WORKBUDDY_OPTIONS {
        on(&id(field), "change", move |_| {
            save_setting(field, json!({"workbuddy":{key:is_checked(field)}}))
        });
    }
    for (field, key) in CODEX_OPTIONS {
        on(&id(field), "change", move |_| {
            let checked = is_checked(field);
            if field == "codex-daily" && checked {
                match checked_times(true) {
                    Ok(times) => save_account_setting(field, json!({key:checked,"times":times})),
                    Err(message) => {
                        set_check(field, false);
                        show_message(message);
                    }
                }
            } else {
                save_account_setting(field, json!({key:checked}));
            }
            SETTINGS.with_borrow(Settings::sync_automation);
        });
    }
    for (field, provider) in [
        ("refresh-codex", "codex"),
        ("refresh-workbuddy", "workbuddy"),
        ("refresh-codexList", "codexList"),
        ("refresh-workbuddyList", "workbuddyList"),
        ("refresh-feed", "feed"),
        ("refresh-models", "models"),
    ] {
        bind_input(field, move || commit_interval(field, provider));
    }
    bind_input("proxy", || {
        if !is_disabled(&id("proxy")) {
            commit_network();
        }
    });
    on(&id("settings"), "submit", |event| event.prevent_default());
    click(&id("add-time"), || {
        let existing = match checked_times(false) {
            Ok(times) => times,
            Err(message) => return show_message(message),
        };
        if let Some(time) = next_warmup_time(&existing) {
            add_time(&time);
        }
        SETTINGS.with_borrow(Settings::sync_automation);
        commit_times();
    });
    click(&id("manage-wake"), || {
        let action = SETTINGS.with_borrow_mut(|settings| {
            if settings.busy {
                return None;
            }
            let action = if yes(&settings.wake["installed"]) {
                "uninstall"
            } else {
                "install"
            };
            settings.busy = true;
            settings.render_wake(settings.wake.clone());
            Some(action)
        });
        let Some(action) = action else {
            return;
        };
        spawn_local(async move {
            let result = invoke("meternest_wake_manage", json!({"action":action})).await;
            SETTINGS.with_borrow_mut(|settings| {
                settings.busy = false;
                match result {
                    Ok(state) => {
                        if action == "uninstall" {
                            set_check("codex-wake", false);
                        }
                        settings.render_wake(state);
                        settings.sync_automation();
                    }
                    Err(failure) => {
                        text("wake-status", error(&failure));
                        disabled(&id("manage-wake"), !yes(&settings.wake["available"]));
                    }
                }
            });
        });
    });
    for provider in AUTOMATION_SOURCES {
        click(&id(&format!("run-{provider}")), move || {
            if provider == "codex" {
                if let Some(account) = SETTINGS.with_borrow(|settings| settings.account.clone()) {
                    account_action(account, "run");
                }
                return;
            }
            SETTINGS.with_borrow_mut(|settings| {
                let mut snapshot = settings.action.clone();
                let flag = if provider == "codex" {
                    "checking"
                } else {
                    "running"
                };
                snapshot[provider][flag] = true.into();
                settings.render_actions(snapshot);
            });
            spawn_local(async move {
                let result = invoke("meternest_automation_run", json!({"source":provider})).await;
                SETTINGS.with_borrow_mut(|settings| {
                    let value = result.unwrap_or_else(|_| {
                        let mut value = settings.action.clone();
                        value[provider] = json!({"running":false,"message":tr!("操作未完成，请检查来源设置与登录状态后重试。")});
                        value
                    });
                    settings.render_actions(value);
                });
            });
        });
    }
    listen("meternest-automation-updated", |value| {
        SETTINGS.with_borrow_mut(|settings| settings.render_global_actions(value))
    });
    listen("meternest-settings-navigate", |value| {
        select_tab(str_val(&value))
    });
    for time in ["06:00", "11:02", "16:05"] {
        add_time(time);
    }
    spawn_local(async move {
        match invoke("meternest_settings_read", json!({})).await {
            Ok(state) => {
                render(&state);
                let times = crate::accounts::load_for_layout().await;
                if seq(&times).len() > 3
                    && SETTINGS.with_borrow(|settings| settings.account.is_none())
                {
                    clear(&id("warmup-times"));
                    for time in seq(&times) {
                        add_time(str_val(time));
                    }
                }
            }
            Err(_) => show_message(tr!("读取设置失败，请关闭后重试")),
        }
        let _ = invoke("meternest_settings_ready", json!({})).await;
    });
}
