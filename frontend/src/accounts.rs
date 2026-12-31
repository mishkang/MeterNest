use crate::dom::*;
use crate::i18n::{message, tr};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;

type Confirmation = (Box<dyn FnOnce()>, Option<El>);

thread_local! {
    static BUSY: Cell<bool> = const { Cell::new(false) };
    static CONFIRM: RefCell<Option<Confirmation>> = const { RefCell::new(None) };
    static ANCHOR: RefCell<Option<El>> = const { RefCell::new(None) };
}

pub(crate) enum Notice { Progress, Done, Warning }

pub(crate) fn notice(key: &'static str, value: String, kind: Notice) {
    let target = id(key);
    set_text(&target, value);
    if key == "codex-account-status" {
        hidden(&id("retry-codex-accounts"), true);
    }
    let delay = match kind {
        Notice::Progress => return,
        Notice::Done => 3000,
        Notice::Warning => 5000,
    };
    // A replacement gets a new text node even when the message is identical.
    let Some(node) = target.first_child() else { return };
    let callback = wasm_bindgen::closure::Closure::once_into_js(move || {
        if target.first_child().as_ref() == Some(&node) {
            set_text(&target, "");
            if key == "codex-account-status" {
                hidden(&id("retry-codex-accounts"), true);
            }
        }
    });
    let _ = window().set_timeout_with_callback_and_timeout_and_arguments_0(
        callback.unchecked_ref(), delay,
    );
}

pub(crate) fn bind_login_copy(button: &'static str, input: &'static str, status: &'static str) {
    click(&id(button), move || {
        let url = id(input);
        focus(&url);
        url.unchecked_into::<web_sys::HtmlInputElement>().select();
        if let Ok(method) = prop(document().as_ref(), "execCommand").dyn_into::<js_sys::Function>()
        {
            if method
                .call1(document().as_ref(), &"copy".into())
                .ok()
                .and_then(|result| result.as_bool())
                == Some(true)
            {
                notice(status, tr!("已复制授权链接"), Notice::Done);
            }
        }
    });
}

fn login_url(url: &str) {
    set_value(&id("codex-login-url"), url);
    hidden(&id("codex-login-url"), url.is_empty());
    for key in ["codex-login-copy", "codex-login-reopen"] {
        disabled(&id(key), url.is_empty());
    }
}

fn load_login_url() {
    spawn_local(async {
        if let Ok(url) = invoke("meternest_codex_accounts", json!({"action":"login-url"})).await {
            if !id("codex-login").hidden() && !id("cancel-codex-login").has_attribute("disabled") {
                login_url(str_val(&url));
            }
        }
    });
}

fn menu() -> El {
    id("codex-account-menu")
}

pub fn close_menu(restore_focus: bool) {
    hidden(&menu(), true);
    if let Some(anchor) = ANCHOR.take() {
        flag(&anchor, "aria-expanded", false);
        if restore_focus {
            focus(&anchor);
        }
    }
}

fn run(action: &str, account: &str) {
    run_with_pid(action, account, Value::Null);
}

fn run_with_pid(action: &str, account: &str, pid: Value) {
    if BUSY.replace(true) {
        return;
    }
    close_menu(false);
    disabled(&id("add-codex-account"), true);
    disabled(&id("refresh-codex-accounts"), true);
    if action == "refresh-all" {
        flag(&id("refresh-codex-accounts"), "aria-busy", true);
        text("refresh-codex-label", tr!("刷新中…"));
    }
    hidden(&id("retry-codex-accounts"), true);
    let login = matches!(action, "add" | "relogin" | "resume-login");
    hidden(&id("codex-login"), !login);
    hidden(&id("cancel-codex-login"), !login);
    if login {
        login_url("");
        if action == "resume-login" { load_login_url(); }
    }
    disabled(&id("cancel-codex-login"), !login);
    if action != "list" {
        text("codex-account-status", match action {
            "refresh-all" => tr!("刷新中…"),
            "add" | "relogin" | "resume-login" => String::new(),
            "switch" => tr!("正在检查…"),
            _ => tr!("正在检测本机 Codex 账号…"),
        });
    }
    let action = action.to_owned();
    let request = json!({"action":action,"id":account,"pid":pid});
    spawn_local(async move {
        match invoke("meternest_codex_accounts", request).await {
            Ok(state) if yes(&state["cancelled"]) => {
                notice("codex-account-status", tr!("已取消 Codex 登录。"), Notice::Done);
            }
            Ok(state) => {
                render(&state);
                if action == "list" && state["loginState"].is_string() {
                    BUSY.set(false);
                    run("resume-login", "");
                    if state["loginState"] == "cancelling" {
                        disabled(&id("cancel-codex-login"), true);
                        text("codex-account-status", tr!("正在取消登录…"));
                    }
                    return;
                }
                let status = match action.as_str() {
                    "refresh-all" if yes(&state["refreshTimedOut"]) => tr!("刷新超时，部分账号可能仍在更新。"),
                    "refresh-all" if !seq(&state["staleAccounts"]).is_empty() => {
                        let names = seq(&state["staleAccounts"]).iter().map(str_val).collect::<Vec<_>>().join(", ");
                        tr!("额度未更新：{0}。请稍后重试。", names)
                    }
                    "import" => tr!("账号已导入"),
                    "switch" if yes(&state["launchFailed"]) => tr!("账号已切换，未能确认 Codex 启动，请检查客户端。"),
                    "switch" => tr!("账号已切换。"),
                    "add" | "relogin" | "resume-login" => tr!("账号登录成功"),
                    "remove" => tr!("账号已移除"),
                    _ => String::new(),
                };
                let warning = (action == "refresh-all" && !status.is_empty())
                    || (action == "switch" && yes(&state["launchFailed"]));
                if action != "list" {
                    notice("codex-account-status", status, if warning { Notice::Warning } else { Notice::Done });
                }
            }
            Err(error) => {
                if !matches!(action.as_str(), "list" | "refresh-all") {
                    if let Ok(state) = invoke("meternest_codex_accounts", json!({"action":"list"})).await {
                        render(&state);
                    }
                }
                let error = error.as_string().or_else(|| prop(&error, "message").as_string());
                notice("codex-account-status", message(&error.unwrap_or_else(|| tr!("操作未完成，请重试"))), Notice::Warning);
                hidden(&id("retry-codex-accounts"), false);
            }
        }
        let restore_focus = document().active_element().is_some_and(|element| element.id() == "cancel-codex-login");
        if login {
            hidden(&id("codex-login"), true);
            login_url("");
        }
        hidden(&id("cancel-codex-login"), true);
        disabled(&id("add-codex-account"), false);
        if action == "refresh-all" {
            flag(&id("refresh-codex-accounts"), "aria-busy", false);
            text("refresh-codex-label", tr!("刷新"));
        }
        disabled(&id("refresh-codex-accounts"), false);
        if restore_focus {
            focus(&id("add-codex-account"));
        }
        BUSY.set(false);
    });
}

fn cancel_login() {
    let button = id("cancel-codex-login");
    disabled(&button, true);
    spawn_local(async move {
        match invoke("meternest_codex_accounts", json!({"action":"cancel-login"})).await {
            Ok(result) if yes(&result) && !button.hidden() => {
                login_url("");
                text("codex-account-status", tr!("正在取消登录…"));
            }
            Err(_) if !button.hidden() => {
                disabled(&button, false);
            }
            _ => {}
        }
    });
}

pub fn refresh() {
    run("list", "");
}

pub async fn load_for_layout() -> Value {
    match invoke("meternest_codex_accounts", json!({"action":"layout"})).await {
        Ok(state) => {
            if !BUSY.get() && !id("codex-account-status").has_child_nodes() {
                render(&state);
            }
            state["layoutTimes"].clone()
        }
        Err(_) => Value::Null,
    }
}

fn button(class: &str, value: &str, action: &str, id: &str) -> El {
    let button = el("button", class, value);
    attr(&button, "type", "button");
    attr(&button, "data-account-action", action);
    attr(&button, "data-account-id", id);
    button
}

pub(crate) fn render_last_read(target: &str, sampled_at: Option<f64>) {
    let element = id(target);
    if let Some(at) = sampled_at.filter(|at| at.is_finite() && *at > 0.0) {
        let date = crate::i18n::date_format(at, &[
            ("timeZone", "Asia/Shanghai"),
            ("month", "2-digit"), ("day", "2-digit"), ("hour", "2-digit"),
            ("minute", "2-digit"), ("hourCycle", "h23"),
        ]);
        set_text(&element, &tr!("上次读取：{0}", date));
        hidden(&element, false);
    } else {
        set_text(&element, "");
        hidden(&element, true);
    }
}

use meternest_model_rules::totals::{pool_percent, quota_sample};

pub(crate) fn render_summary(provider: &str, count: usize, label: &str, amount: &str) {
    text(&format!("{provider}-accounts-count"), format!(" - {count}"));
    let summary = id(&format!("{provider}-accounts-summary"));
    clear(&summary);
    append(&summary, &[el("span", "", format!("{label} ")), el("strong", "", amount)]);
    attr(&summary, "title", &format!("{label} {amount}"));
}

fn render_quota(container: &El, quota: &Value) {
    clear(container);
    let windows_row = el("div", "codex-account-quota-windows", "");
    let mut timed = Vec::new();
    for minutes in [300.0, 10080.0] {
        let line = el("div", "codex-account-quota-line", "");
        let track = el("span", "codex-account-quota-track", "");
        attr(&track, "aria-hidden", "true");
        let sample = quota_sample(quota, minutes);
        let label = if let Some((window, percent)) = sample {
            timed.push(window);
            let fill = el("span", "codex-account-quota-fill", "");
            style(&fill, "width", &format!("{percent}%"));
            class(&fill, "low", percent <= 15.0);
            append(&track, &[fill]);
            tr!("{0}% 剩余", percent)
        } else {
            class(&line, "missing", true);
            "--".into()
        };
        append(&line, &[
            el("span", "", crate::panel::duration(&json!(minutes))),
            track,
            el("strong", "codex-account-quota-percent", label),
        ]);
        append(&windows_row, &[line]);
    }
    append(container, &[windows_row]);
    let details = el("div", "codex-account-quota-details", "");
    if let Some(count) = quota["resetCredits"].as_i64() {
        append(&details, &[el("span", "reset-count", tr!("可用重置次数：{0}", count))]);
    }
    let now = js_sys::Date::now();
    for window in timed {
        if number(&window["windowDurationMins"]) == 300.0 && quota["pendingWindow"] == true {
            append(&details, &[el("span", "", tr!("5小时窗口待确认"))]);
            continue;
        }
        let Some(at) = window["resetsAt"].as_f64()
            .map(|seconds| seconds * 1000.0)
            .filter(|time| time.is_finite() && *time > now)
        else { continue };
        let date = crate::i18n::date_format(at, &[
            ("timeZone", "Asia/Shanghai"),
            ("month", "2-digit"), ("day", "2-digit"), ("hour", "2-digit"),
            ("minute", "2-digit"), ("second", "2-digit"), ("hourCycle", "h23"),
        ]);
        let label = match number(&window["windowDurationMins"]) {
            300.0 => tr!("5小时恢复：{0}", date),
            10080.0 => tr!("7天恢复：{0}", date),
            _ => tr!("额度恢复：{0}", date),
        };
        append(&details, &[el("span", "", label)]);
    }
    append(container, &[details]);
    hidden(container, false);
}

fn render_subscription(metadata: &El, account: &Value) {
    clear(metadata);
    let plan = str_val(&account["plan"]);
    if !plan.is_empty() {
        append(metadata, &[el("span", "plan-badge", plan)]);
    }
    if let Some(until) = account["subscriptionUntil"].as_f64().filter(|date| *date > 0.0) {
        let date = crate::i18n::date_format(until, &[
            ("timeZone", "Asia/Shanghai"),
            ("year", "numeric"), ("month", "2-digit"), ("day", "2-digit"),
            ("hour", "2-digit"), ("minute", "2-digit"), ("second", "2-digit"),
            ("hourCycle", "h23"),
        ]);
        let label = if until > js_sys::Date::now() {
            tr!("套餐有效期至 {0}", date)
        } else {
            tr!("上次记录到期时间：{0}", date)
        };
        append(metadata, &[el("span", "", label)]);
    } else if matches!(plan, "Go" | "Plus" | "Pro" | "Business" | "Enterprise" | "Edu") {
        append(metadata, &[el("span", "", tr!("套餐有效期未知"))]);
    }
    hidden(metadata, !metadata.has_child_nodes());
    attr(metadata, "title", metadata.text_content().unwrap_or_default());
}

pub(crate) fn account_actions(active: bool, more: El) -> El {
    let actions = el("div", "account-row-actions", "");
    if active {
        let current = el("span", "codex-account-state", "");
        attr(&current, "role", "img");
        attr(&current, "aria-label", tr!("当前登录"));
        let icon = el("span", "", "✓");
        attr(&icon, "aria-hidden", "true");
        append(&current, &[icon]);
        append(&actions, &[current]);
    }
    append(&actions, &[more]);
    actions
}

fn row(account: &Value, pending: bool) -> El {
    let email = str_val(&account["email"]);
    let account_id = str_val(&account["id"]);
    let active = yes(&account["active"]);
    let lapsed = yes(&account["needsLogin"]);
    let row = el("div", "setting-row codex-account-row", "");
    let avatar = el("span", "codex-account-icon", email.chars().next()
        .map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "C".into()));
    attr(&avatar, "aria-hidden", "true");
    let title = el("div", "codex-account-name", "");
    attr(&title, "title", email);
    append(&title, &[el("strong", "", email)]);
    if lapsed {
        append(&title, &[el("span", "codex-account-state codex-account-expired", tr!("需重新登录"))]);
    }
    let copy = el("div", "row-copy", "");
    let metadata = el("div", "codex-account-meta", "");
    attr(&metadata, "data-subscription-account", account_id);
    render_subscription(&metadata, account);
    append(&title, &[metadata]);
    append(&copy, &[title]);
    let quota = el("div", "codex-account-quota", "");
    attr(&quota, "data-quota-account", account_id);
    if !pending {
        render_quota(&quota, &account["quota"]);
    }
    append(&copy, &[quota]);
    append(&row, &[avatar, copy]);
    if pending {
        append(&row, &[button("account-action", &tr!("导入"), "import", account_id)]);
    } else {
        let more = button("account-more", "⋯", "menu", account_id);
        attr(&more, "aria-label", tr!("账号操作"));
        attr(&more, "data-email", email);
        attr(&more, "aria-expanded", "false");
        flag(&more, "data-active", active);
        flag(&more, "data-lapsed", lapsed);
        append(&row, &[account_actions(active, more)]);
    }
    row
}

fn render(state: &Value) {
    for (key, target, pending) in [
        ("accounts", "saved-codex-accounts", false),
        ("detected", "detected-codex-accounts", true),
    ] {
        let section = id(target);
        clear(&section);
        let accounts = state[key].as_array().map(Vec::as_slice).unwrap_or_default();
        if pending {
            hidden(&id("detected-codex-section"), accounts.is_empty());
        } else if accounts.is_empty() {
            append(&section, &[el("p", "codex-account-empty", tr!("尚未添加 Codex 账号"))]);
        }
        if !pending {
            let latest = accounts.iter().filter_map(|account| {
                let quota = &account["quota"];
                let sampled = quota["sampledAt"].as_f64().filter(|at| at.is_finite() && *at > 0.0)?;
                (!seq(&quota["windows"]).is_empty() || quota["resetCredits"].is_number()).then_some(sampled)
            }).reduce(f64::max);
            render_last_read("codex-accounts-read", latest);
            render_summary("codex", accounts.len(), &tr!("总额度"), &pool_percent(accounts));
        }
        for account in crate::account_order::sorted(&section, accounts) {
            let item = row(account, pending);
            if !pending {
                crate::account_order::attach(&section, &item, str_val(&account["id"]));
            }
            append(&section, &[item]);
        }
    }
}

fn open_menu(anchor: El, account: &str) {
    let was_open = get_attr(&anchor, "aria-expanded") == "true";
    close_menu(false);
    if was_open {
        return;
    }
    let menu = menu();
    clear(&menu);
    let active = get_attr(&anchor, "data-active") == "true";
    let lapsed = get_attr(&anchor, "data-lapsed") == "true";
    if lapsed {
        append(&menu, &[button("", &tr!("重新登录"), "relogin", account)]);
    } else if !active {
        let switch = button("", &tr!("切换账号"), "switch", account);
        disabled(&switch, BUSY.get());
        append(&menu, &[switch]);
    }
    append(&menu, &[button("", &tr!("自动任务"), "automation", account)]);
    if !active {
        append(&menu, &[button("account-remove", &tr!("移除账号"), "remove", account)]);
    }
    let Some(first) = menu.query_selector("button:enabled").ok().flatten() else { return };
    hidden(&menu, false);
    flag(&anchor, "aria-expanded", true);
    let rect = anchor.get_bounding_client_rect();
    let height = menu.offset_height() as f64;
    let limit = window().inner_height().ok().and_then(|value| value.as_f64()).unwrap_or_default();
    let top = if rect.bottom() + height + 5.0 <= limit { rect.bottom() + 5.0 } else { rect.top() - height - 5.0 };
    style(&menu, "top", &format!("{}px", top.max(0.0)));
    style(&menu, "left", &format!("{}px", (rect.right() - menu.offset_width() as f64).max(0.0)));
    focus(&first.unchecked_into());
    ANCHOR.replace(Some(anchor));
}

fn confirm(action: &'static str, id_value: String, prompt: String) {
    let anchor = ANCHOR.with_borrow(Clone::clone);
    close_menu(false);
    show_confirmation(None, prompt, anchor, move || run(action, &id_value));
}

pub(crate) fn show_confirmation(target: Option<&str>, prompt: String, anchor: Option<El>, accept: impl FnOnce() + 'static) {
    CONFIRM.replace(Some((Box::new(accept), anchor)));
    let switching = target.is_some();
    let dialog = id("codex-account-confirm");
    class(&dialog, "switch-confirm", switching);
    let title = id("codex-account-target");
    hidden(&title, !switching);
    set_text(&title, target.unwrap_or_default());
    attr(&dialog, "aria-labelledby", if switching { "codex-account-target" } else { "codex-account-confirm-text" });
    if switching {
        attr(&dialog, "aria-describedby", "codex-account-confirm-text");
    } else {
        let _ = dialog.remove_attribute("aria-describedby");
    }
    text("codex-account-accept", if switching { tr!("确认切换") } else { tr!("确定") });
    text("codex-account-confirm-text", prompt);
    hidden(&id("codex-account-confirm"), false);
    if switching { focus(&title); } else { focus(&id("codex-account-cancel")); }
}

fn close_confirm(accept: bool) {
    hidden(&id("codex-account-confirm"), true);
    if let Some((on_accept, anchor)) = CONFIRM.take() {
        if accept {
            on_accept();
        } else if let Some(anchor) = anchor {
            focus(&anchor);
        }
    }
}

pub fn start() {
    let popup = el("div", "codex-account-menu", "");
    attr(&popup, "id", "codex-account-menu");
    hidden(&popup, true);
    append(&body(), &[popup]);
    listen("codex-switch-progress", |event| {
        if !BUSY.get() { return; }
        text("codex-account-status", match str_val(&event["stage"]) {
            "quit" => tr!("正在退出 Codex…"),
            "switch" => tr!("正在切换账号…"),
            "proxy" => tr!("正在使用代理启动 Codex…"),
            "launch" => tr!("正在启动 Codex…"),
            _ => return,
        });
    });
    listen("meternest-codex-subscription", |event| {
        for element in all("[data-subscription-account]") {
            if get_attr(&element, "data-subscription-account") == str_val(&event["id"]) {
                render_subscription(&element, &event);
            }
        }
    });
    listen("meternest-codex-account-quota", |event| {
        for element in all("[data-quota-account]") {
            if get_attr(&element, "data-quota-account") == str_val(&event["id"]) {
                render_quota(&element, &event["quota"]);
            }
        }
    });
    click(&id("refresh-codex-accounts"), || run("refresh-all", ""));
    click(&id("add-codex-account"), || run("add", ""));
    listen("codex-login-ready", |_| load_login_url());
    bind_login_copy("codex-login-copy", "codex-login-url", "codex-account-status");
    click(&id("codex-login-reopen"), || spawn_local(async {
        if invoke("meternest_codex_accounts", json!({"action":"reopen-login"})).await.is_err()
            && !id("codex-login").hidden() {
            notice("codex-account-status", tr!("无法打开浏览器。"), Notice::Warning);
        }
    }));
    click(&id("cancel-codex-login"), cancel_login);
    click(&id("retry-codex-accounts"), refresh);
    click(&id("codex-account-cancel"), || close_confirm(false));
    click(&id("codex-account-accept"), || close_confirm(true));
    on(&document(), "click", |event| {
        let target = event_target(&event).and_then(|node| node.dyn_into::<web_sys::Element>().ok());
        let action = target.and_then(|element| element.closest("[data-account-action]").ok().flatten());
        let Some(action) = action else {
            close_menu(false);
            return;
        };
        let action: El = action.unchecked_into();
        let id = get_attr(&action, "data-account-id");
        let operation = get_attr(&action, "data-account-action");
        if BUSY.get() && !matches!(operation.as_str(), "menu" | "automation") {
            return;
        }
        match operation.as_str() {
            "menu" => open_menu(action, &id),
            "switch" => {
                let anchor = ANCHOR.with_borrow(Clone::clone);
                close_menu(false);
                spawn_local(async move {
                    let Ok(state) = invoke("meternest_client_proxy", json!({"action":"read"})).await else {
                        notice("codex-account-status", tr!("客户端状态已变化，请重新确认切换。"), Notice::Warning);
                        return;
                    };
                    if BUSY.get() || CONFIRM.with_borrow(Option::is_some) { return; }
                    let pid = state["pid"].clone();
                    let prompt = if pid.is_number() {
                        tr!("切换账号将退出并重新启动 Codex。请先保存任务，是否继续？")
                    } else {
                        tr!("将本机 Codex 切换到所选账号？")
                    };
                    let email = anchor.as_ref().map(|el| get_attr(el, "data-email")).unwrap_or_default();
                    show_confirmation(Some(&email), prompt, anchor, move || run_with_pid("switch", &id, pid));
                });
            }
            "remove" => confirm("remove", id, tr!("从 MeterNest 移除此账号？")),
            "automation" => crate::settings::open_account_automation(id),
            "import" => run("import", &id),
            "relogin" => run("relogin", &id),
            _ => {}
        }
    });
    on(&document(), "keydown", |event| {
        if key(&event) == "Escape" {
            if CONFIRM.with_borrow(Option::is_some) {
                event.prevent_default();
                close_confirm(false);
            } else if !menu().hidden() {
                event.prevent_default();
                close_menu(true);
            }
        }
    });
    on(&query(".settings-sections"), "scroll", |_| close_menu(false));
    on(&window(), "resize", |_| close_menu(false));
}
