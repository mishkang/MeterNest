use super::*;
use crate::accounts::{notice, Notice};

const STATUS: &str = "workbuddy-account-message";
use std::cell::Cell;

thread_local! {
    static SELECTED: Cell<bool> = const { Cell::new(false) };
    static TASK: RefCell<Option<String>> = const { RefCell::new(None) };
    static SNAPSHOT: RefCell<Value> = const { RefCell::new(Value::Null) };
    static TASK_WRITES: RefCell<HashMap<String, u64>> = RefCell::new(HashMap::new());
    static MENU_ANCHOR: RefCell<Option<El>> = const { RefCell::new(None) };
}

fn command(action: &str, account: &str, patch: Value) {
    let args = json!({"action":action,"id":account,"value":patch});
    let pending = match (action, patch_field(&args["value"])) {
        ("save", Some(field)) => {
            let version = begin_save(if field == "notify" {
                "workbuddy-account-notify"
            } else {
                "workbuddy-account-daily"
            });
            let key = format!("{account}/{field}");
            TASK_WRITES.with_borrow_mut(|writes| writes.insert(key.clone(), version));
            Some((key, version))
        }
        _ => None,
    };
    spawn_local(async move {
        let answer = invoke("meternest_workbuddy_accounts", args.clone()).await;
        let latest = pending.as_ref().is_none_or(|(key, version)| {
            TASK_WRITES.with_borrow_mut(|writes| {
                if writes.get(key) != Some(version) {
                    return false;
                }
                writes.remove(key);
                true
            })
        });
        match answer {
            Ok(state) => {
                render(state);
                if latest && args["value"]["notify"] == true {
                    authorize_notifications();
                }
            }
            Err(reason) => {
                if latest {
                    if pending.is_some() {
                        SNAPSHOT.with_borrow(render_task);
                    }
                    if pending.is_some() || TASK.with_borrow(Option::is_some) {
                        show_message(error(&reason));
                    } else {
                        notice(STATUS, error(&reason), Notice::Warning);
                    }
                }
            }
        }
        if pending.is_some() {
            finish_save();
        }
    });
}

fn patch_field(patch: &Value) -> Option<&str> {
    patch.as_object()?.keys().next().map(String::as_str)
}

pub(super) fn sync_sources() {
    let codex = source("codex");
    let workbuddy = source("workbuddy");
    hidden(&query(".account-source"), !(codex && workbuddy));
    set_provider(workbuddy && (!codex || SELECTED.get()));
}

pub(super) fn refresh_selected() {
    if SELECTED.get() {
        command("list", "", Value::Null);
    } else {
        crate::accounts::refresh();
    }
}

pub(super) fn leave_task() {
    TASK.take();
    close_menu(false);
}

fn set_provider(workbuddy: bool) {
    SELECTED.set(workbuddy);
    crate::accounts::close_menu(false);
    close_menu(false);
    flag(&id("accounts-codex"), "aria-pressed", !workbuddy);
    flag(&id("accounts-workbuddy"), "aria-pressed", workbuddy);
    hidden(&id("accounts-codex-panel"), workbuddy);
    hidden(&id("accounts-workbuddy-panel"), !workbuddy);
}

fn render_task(value: &Value) {
    let Some(task) = TASK.with_borrow(Clone::clone) else {
        return;
    };
    let Some(row) = seq(&value["accounts"]).iter().find(|row| row["id"] == task) else {
        return;
    };
    text("page-description", str_val(&row["name"]));
    for field in ["notify", "daily"] {
        if !TASK_WRITES.with_borrow(|writes| writes.contains_key(&format!("{task}/{field}"))) {
            set_check(&format!("workbuddy-account-{field}"), yes(&row[field]));
        }
    }
    for field in [
        "workbuddy-account-notify",
        "workbuddy-account-daily",
        "workbuddy-account-run",
    ] {
        disabled(&id(field), yes(&row["needsLogin"]));
    }
    disabled(
        &id("workbuddy-account-run"),
        yes(&row["needsLogin"]) || yes(&row["busy"]) || yes(&row["desktopOnly"]),
    );
    let mut status = if yes(&row["needsLogin"]) {
        tr!("需要重新登录")
    } else {
        match str_val(&row["checkin"]["outcome"]) {
            "own-app" => tr!("请在 WorkBuddy 客户端签到"),
            "checking" => tr!("正在检查…"),
            "error" => i18n::message(str_val(&row["checkin"]["message"])),
            status => tr!(outcome_label(status)),
        }
    };
    if row["checkin"]["credit"].is_number() {
        status.push_str(&tr!(
            " · +{0} 积分",
            i18n::credits(&row["checkin"]["credit"], false)
        ));
    }
    text("workbuddy-account-action-status", status);
}

fn render(value: Value) {
    close_menu(false);
    let list = id("saved-workbuddy-accounts");
    clear(&list);
    let accounts = seq(&value["accounts"]);
    let busy = accounts.iter().any(|row| yes(&row["busy"]));
    let refresh = id("refresh-workbuddy-accounts");
    disabled(&refresh, busy || yes(&value["switching"]) || yes(&value["authorizing"]));
    flag(&refresh, "aria-busy", busy);
    let latest = accounts.iter().filter_map(|row| row["at"].as_i64()).filter(|at| *at > 0).max().map(|at| at as f64);
    crate::accounts::render_last_read("workbuddy-accounts-read", latest);
    let total = meternest_model_rules::totals::points(accounts);
    let amount = total.map(|n| i18n::credits(&json!(n), true)).unwrap_or_else(|| "--".into());
    crate::accounts::render_summary("workbuddy", accounts.len(), &tr!("总积分"), &amount);
    let detected = &value["detected"];
    let detected_list = id("detected-workbuddy-accounts");
    clear(&detected_list);
    hidden(&id("detected-workbuddy-section"), detected.is_null());
    if accounts.is_empty() {
        append(
            &list,
            &[el(
                "p",
                "codex-account-empty",
                tr!("尚未添加 WorkBuddy 账号"),
            )],
        );
    }
    for (row, pending) in crate::account_order::sorted(&list, accounts)
        .into_iter()
        .map(|row| (row, false))
        .chain(detected.as_object().map(|_| (detected, true)))
    {
        let name = str_val(&row["name"]);
        let account = str_val(&row["id"]);
        let item = el("div", "setting-row codex-account-row", "");
        let avatar = el(
            "span",
            "codex-account-icon",
            name.chars().next().unwrap_or('W').to_string(),
        );
        let copy = el("div", "row-copy", "");
        let title = el("div", "codex-account-name", "");
        attr(&title, "title", name);
        append(&title, &[el("strong", "", name)]);
        if yes(&row["desktopNeedsLogin"]) {
            append(&title, &[el("span", "codex-account-state codex-account-expired", tr!("需重新登录"))]);
        }
        if yes(&row["needsLogin"]) {
            append(
                &title,
                &[el(
                    "span",
                    "codex-account-state codex-account-expired",
                    tr!("需要授权"),
                )],
            );
        }
        let plan = str_val(&row["plan"]);
        if !plan.is_empty() {
            append(&title, &[el("span", "codex-account-meta", plan)]);
        }
        append(&copy, &[title]);
        if row["balance"].is_number() {
            let totals = el("div", "account-points", "");
            let total = el("div", "points-total", "");
            append(&total, &[el("span", "", tr!("总剩余积分")),
                el("strong", "", i18n::credits(&row["balance"], true))]);
            let breakdown = el("div", "points-breakdown", "");
            let legend = el("div", "points-legend", "");
            for (kind, label) in [("base", "套餐基础积分"),
                                  ("reward", "平台奖励积分"), ("purchased", "购买积分")] {
                let amount = &row["breakdown"][kind];
                if amount.is_number() {
                    let column = el("div", "", "");
                    attr(&column, "data-kind", kind);
                    append(&column, &[el("span", "", tr!(label)),
                        el("strong", "", i18n::credits(amount, false))]);
                    append(&legend, &[column]);
                }
            }
            append(&breakdown, &[legend]);
            let bar = el("div", "balance-bar", "");
            for kind in ["base", "reward", "purchased", "bonus", "other"] {
                let amount = row["breakdown"][kind].as_f64().unwrap_or_default();
                if amount > 0.0 {
                    let part = el("span", "", "");
                    attr(&part, "data-kind", kind);
                    style(&part, "flex-grow", &amount.to_string());
                    append(&bar, &[part]);
                }
            }
            if bar.has_child_nodes() {
                append(&breakdown, &[bar]);
            }
            append(&totals, &[total, breakdown]);
            append(&copy, &[totals]);
        } else {
            append(&copy, &[el("small", "", tr!("尚未读取"))]);
        }
        let details = el("div", "codex-account-quota-details", "");
        if let Some(message) = row["error"].as_str().filter(|value| !value.is_empty()) {
            let message = i18n::message(message);
            let error = el("span", "", &message);
            attr(&error, "title", message);
            append(&details, &[error]);
        }
        if details.has_child_nodes() {
            append(&copy, &[details]);
        }
        let action = if pending {
            let import = el("button", "account-action", tr!("导入"));
            attr(&import, "type", "button");
            disabled(&import, yes(&row["busy"]));
            let account = account.to_owned();
            click(&import, move || command("import", &account, Value::Null));
            import
        } else {
            let more = el("button", "account-more", "⋯");
            attr(&more, "type", "button");
            attr(&more, "aria-label", tr!("{0} 的账号操作", name));
            flag(&more, "aria-expanded", false);
            click(&more, {
                let more = more.clone();
                let account = account.to_owned();
                move || open_menu(more.clone(), &account)
            });
            crate::accounts::account_actions(yes(&row["active"]), more)
        };
        append(&item, &[avatar, copy]);
        append(&item, &[action]);
        if !pending {
            crate::account_order::attach(&list, &item, account);
        }
        append(if pending { &detected_list } else { &list }, &[item]);
    }
    hidden(&id("workbuddy-login"), !yes(&value["authorizing"]) || yes(&value["switching"]));
    disabled(&id("add-workbuddy-account"), yes(&value["authorizing"]) || yes(&value["switching"]));
    disabled(&id("workbuddy-login-cancel"), yes(&value["saving"]));
    let url = str_val(&value["url"]);
    set_value(&id("workbuddy-login-url"), if id("workbuddy-login").hidden() { "" } else { url });
    hidden(&id("workbuddy-login-url"), url.is_empty());
    for field in ["workbuddy-login-reopen", "workbuddy-login-copy"] {
        disabled(&id(field), url.is_empty());
    }
    let message = str_val(&value["message"]);
    if yes(&value["switching"]) {
        notice(STATUS, tr!("正在切换账号…"), Notice::Progress);
    } else if !message.is_empty() {
        let kind = if yes(&value["warning"]) { Notice::Warning } else { Notice::Done };
        notice(STATUS, i18n::message(message), kind);
    } else if yes(&value["desktopConflict"]) && !yes(&value["authorizing"])
        && !seq(&value["accounts"]).iter().any(|row| yes(&row["active"]))
        && SNAPSHOT.with_borrow(|old| !yes(&old["desktopConflict"]))
    {
        notice(STATUS, tr!("尚未确认客户端账号。请打开 WorkBuddy，若仍是原账号，请点击左下角头像切换账号。"), Notice::Warning);
    } else if SNAPSHOT.with_borrow(|old| yes(&old["switching"])
        || (!yes(&old["authorizing"]) && yes(&value["authorizing"]))) {
        text(STATUS, "");
    }
    render_task(&value);
    SNAPSHOT.replace(value);
}

fn close_menu(restore: bool) {
    hidden(&id("workbuddy-account-menu"), true);
    if let Some(anchor) = MENU_ANCHOR.take() {
        flag(&anchor, "aria-expanded", false);
        if restore {
            focus(&anchor);
        }
    }
}

fn confirm_client(action: &'static str, row: &Value, conflict: bool, anchor: Option<El>) {
    let message = match action {
        "switch-client" => {
            tr!("将本机 WorkBuddy 切换到所选账号？")
        }
        "remove" => tr!("从 MeterNest 移除此账号？"),
        "relogin-client" => tr!("请在 WorkBuddy 中登录「{0}」。登录成功后，MeterNest 会自动更新登录备份。", str_val(&row["name"])),
        "open-client" if conflict => tr!("打开 WorkBuddy 后，点击左下角头像 → 切换账号，选择「{0}」。", str_val(&row["name"])),
        _ => tr!(
            "要切换到「{0}」，请先导入该账号的登录信息。点击「确定」打开 WorkBuddy，登录后回到 MeterNest，在「检测到的本机账号」中点击「导入」。",
            str_val(&row["name"])
        ),
    };
    let account = str_val(&row["id"]).to_owned();
    let target = (action == "switch-client").then(|| str_val(&row["name"]));
    crate::accounts::show_confirmation(target, message, anchor, move || {
        command(if action == "relogin-client" { "open-client" } else { action }, &account, Value::Null);
    });
}

fn open_menu(anchor: El, account: &str) {
    let opened = get_attr(&anchor, "aria-expanded") == "true";
    close_menu(false);
    if opened {
        return;
    }
    SNAPSHOT.with_borrow(|state| {
        let Some(row) = seq(&state["accounts"])
            .iter()
            .find(|row| row["id"] == account)
        else {
            return;
        };
        let menu = id("workbuddy-account-menu");
        clear(&menu);
        let active = yes(&row["active"]);
        let conflict = yes(&state["desktopConflict"]);
        let mut actions = Vec::new();
        let saved = yes(&row["desktopSaved"]) && !conflict;
        if !active && !yes(&row["desktopNeedsLogin"]) && (saved || !yes(&row["needsLogin"])) {
            actions.push((if saved { "switch-client" } else { "open-client" }, "切换账号"));
        }
        if yes(&row["desktopNeedsLogin"]) {
            actions.push(("relogin-client", "重新登录"));
        }
        if yes(&row["needsLogin"]) {
            actions.push(("relogin", "重新授权积分"));
        }
        actions.push(("task", "自动任务"));
        if !active && !conflict {
            actions.push(("remove", "移除账号"));
        }
        for (action, label) in actions {
            let button = el(
                "button",
                if action == "remove" {
                    "account-remove"
                } else {
                    ""
                },
                tr!(label),
            );
            attr(&button, "type", "button");
            attr(&button, "data-menu-action", action);
            if matches!(action, "switch-client" | "open-client") {
                disabled(&button, yes(&state["switching"]) || yes(&state["authorizing"]));
            }
            click(&button, {
                let row = row.clone();
                move || {
                    let anchor = MENU_ANCHOR.with_borrow(Clone::clone);
                    close_menu(false);
                    match action {
                        "task" => open_task(&row),
                        "switch-client" | "open-client" | "relogin-client" | "remove" => {
                            confirm_client(action, &row, conflict, anchor);
                        }
                        _ => command(action, str_val(&row["id"]), Value::Null),
                    }
                }
            });
            append(&menu, &[button]);
        }
        hidden(&menu, false);
        flag(&anchor, "aria-expanded", true);
        let rect = anchor.get_bounding_client_rect();
        let height = menu.offset_height() as f64;
        let limit = window()
            .inner_height()
            .ok()
            .and_then(|v| v.as_f64())
            .unwrap_or_default();
        let top = if rect.bottom() + height + 5.0 <= limit {
            rect.bottom() + 5.0
        } else {
            rect.top() - height - 5.0
        };
        style(&menu, "top", &format!("{}px", top.max(0.0)));
        style(
            &menu,
            "left",
            &format!("{}px", (rect.right() - menu.offset_width() as f64).max(0.0)),
        );
        MENU_ANCHOR.replace(Some(anchor));
        if let Some(first) = menu.query_selector("button:enabled").ok().flatten() {
            focus(&first.unchecked_into());
        }
    });
}

fn open_task(row: &Value) {
    let desktop = yes(&row["desktopOnly"]) && yes(&row["active"]);
    hidden(&id("codex-accounts-settings"), true);
    hidden(
        &id(if desktop {
            "automation-settings"
        } else {
            "workbuddy-task-settings"
        }),
        false,
    );
    text("page-title", tr!("自动任务"));
    text("page-description", str_val(&row["name"]));
    if desktop {
        spawn_local(async {
            if let Ok(value) = invoke("meternest_automation_state", json!({})).await {
                SETTINGS.with_borrow_mut(|settings| settings.render_global_actions(value));
            }
        });
    } else {
        TASK.replace(Some(str_val(&row["id"]).into()));
        SNAPSHOT.with_borrow(render_task);
    }
    focus(&id(if desktop {
        "back-from-workbuddy-legacy"
    } else {
        "back-from-workbuddy-task"
    }));
}

pub(super) fn start() {
    let menu = el("div", "codex-account-menu", "");
    attr(&menu, "id", "workbuddy-account-menu");
    hidden(&menu, true);
    append(&body(), &[menu]);
    for (tab, workbuddy) in [("accounts-codex", false), ("accounts-workbuddy", true)] {
        click(&id(tab), move || {
            if !source(if workbuddy { "workbuddy" } else { "codex" }) {
                return;
            }
            set_provider(workbuddy);
            refresh_selected();
        });
    }
    click(&id("refresh-workbuddy-accounts"), || command("refresh-all", "", Value::Null));
    on(&query(".settings-sections"), "scroll", |_| {
        close_menu(false)
    });
    on(&window(), "resize", |_| close_menu(false));
    on(&window(), "focus", |_| {
        if SELECTED.get() {
            command("list", "", Value::Null);
        }
    });
    for (node, action) in [
        ("add-workbuddy-account", "add"),
        ("workbuddy-login-reopen", "reopen"),
        ("workbuddy-login-cancel", "cancel"),
    ] {
        click(&id(node), move || command(action, "", Value::Null));
    }
    crate::accounts::bind_login_copy("workbuddy-login-copy", "workbuddy-login-url", STATUS);
    for node in ["back-from-workbuddy-task", "back-from-workbuddy-legacy"] {
        click(&id(node), || select_tab("codex-accounts"));
    }
    for (node, field) in [
        ("workbuddy-account-notify", "notify"),
        ("workbuddy-account-daily", "daily"),
    ] {
        on(&id(node), "change", move |_| {
            if let Some(account) = TASK.with_borrow(Clone::clone) {
                command("save", &account, json!({field:is_checked(node)}));
            }
        });
    }
    click(&id("workbuddy-account-run"), || {
        if let Some(account) = TASK.with_borrow(Clone::clone) {
            command("run", &account, Value::Null);
        }
    });
    listen("meternest-workbuddy-accounts", render);
    on(&document(), "click", |event| {
        let inside = event_target(&event).is_some_and(|target| {
            id("workbuddy-account-menu").contains(Some(&target))
                || MENU_ANCHOR.with_borrow(|anchor| {
                    anchor
                        .as_ref()
                        .is_some_and(|node| node.contains(Some(&target)))
                })
        });
        if !inside {
            close_menu(false);
        }
    });
    on(&document(), "keydown", |event| {
        if key(&event) == "Escape" && !id("workbuddy-account-menu").hidden() {
            event.prevent_default();
            close_menu(true);
        }
    });
}
