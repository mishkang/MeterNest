use super::*;
use std::cell::Cell;

thread_local! {
    static SELECTED: Cell<bool> = const { Cell::new(false) };
    static TASK: RefCell<Option<String>> = const { RefCell::new(None) };
    static SNAPSHOT: RefCell<Value> = const { RefCell::new(Value::Null) };
    static TASK_WRITES: RefCell<HashMap<String, u64>> = RefCell::new(HashMap::new());
    static ACCOUNT_CONFIRM: RefCell<Option<(&'static str, String)>> = const { RefCell::new(None) };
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
                    show_message(error(&reason));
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

fn provider(workbuddy: bool) {
    SELECTED.set(workbuddy);
    crate::accounts::close_menu(false);
    close_menu(false);
    flag(&id("accounts-codex"), "aria-pressed", !workbuddy);
    flag(&id("accounts-workbuddy"), "aria-pressed", workbuddy);
    hidden(&id("accounts-codex-panel"), workbuddy);
    hidden(&id("accounts-workbuddy-panel"), !workbuddy);
    refresh_selected();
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
    } else if yes(&row["desktopOnly"]) {
        tr!("切换到此账号后可立即签到。")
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
    let detected = &value["detected"];
    let detected_list = id("detected-workbuddy-accounts");
    clear(&detected_list);
    hidden(&id("detected-workbuddy-section"), detected.is_null());
    if seq(&value["accounts"]).is_empty() {
        append(
            &list,
            &[el(
                "p",
                "codex-account-empty",
                tr!("尚未添加 WorkBuddy 账号"),
            )],
        );
    }
    for (row, pending) in seq(&value["accounts"])
        .iter()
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
        append(&title, &[el("strong", "", name)]);
        if yes(&row["active"]) {
            append(
                &title,
                &[el("span", "codex-account-state", tr!("当前登录"))],
            );
        }
        if yes(&row["needsLogin"]) {
            append(
                &title,
                &[el(
                    "span",
                    "codex-account-state codex-account-expired",
                    tr!("需重新登录"),
                )],
            );
        }
        append(&copy, &[title]);
        if row["plan"].is_string() {
            append(&copy, &[el("small", "", str_val(&row["plan"]))]);
        }
        if row["balance"].is_number() {
            append(
                &copy,
                &[el(
                    "small",
                    "",
                    tr!("{0} 剩余积分", i18n::credits(&row["balance"], true)),
                )],
            );
        } else {
            append(&copy, &[el("small", "", tr!("尚未读取"))]);
        }
        let at = row["at"].as_i64().unwrap_or(0);
        if at > 0 {
            append(
                &copy,
                &[el(
                    "small",
                    "",
                    tr!("上次读取：{0}", i18n::date_format(at as f64, &SHORT_DATE)),
                )],
            );
        }
        if let Some(message) = row["error"].as_str().filter(|value| !value.is_empty()) {
            append(&copy, &[el("small", "", i18n::message(message))]);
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
            more
        };
        append(&item, &[avatar, copy, action]);
        append(if pending { &detected_list } else { &list }, &[item]);
    }
    hidden(&id("workbuddy-login"), !yes(&value["authorizing"]));
    disabled(&id("add-workbuddy-account"), yes(&value["authorizing"]));
    disabled(&id("workbuddy-login-cancel"), yes(&value["saving"]));
    let url = str_val(&value["url"]);
    set_value(&id("workbuddy-login-url"), url);
    hidden(&id("workbuddy-login-url"), url.is_empty());
    for field in ["workbuddy-login-reopen", "workbuddy-login-copy"] {
        disabled(&id(field), url.is_empty());
    }
    if let Some(message) = value["message"].as_str() {
        text("workbuddy-account-message", i18n::message(message));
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
        let mut actions = Vec::new();
        if yes(&row["needsLogin"]) {
            actions.push((
                if yes(&row["browserNeedsLogin"]) {
                    "relogin"
                } else {
                    "open-client"
                },
                "重新登录",
            ));
        } else if !active {
            actions.push((
                if yes(&row["desktopSaved"]) {
                    "switch-client"
                } else {
                    "open-client"
                },
                "切换账号",
            ));
        }
        actions.push(("task", "自动任务"));
        if !active {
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
            click(&button, {
                let row = row.clone();
                move || {
                    close_menu(false);
                    match action {
                        "task" => open_task(&row),
                        "switch-client" | "open-client" | "remove" => {
                            ACCOUNT_CONFIRM.replace(Some((action, str_val(&row["id"]).into())));
                            let message = match action {
                                "switch-client" => {
                                    tr!("将本机 WorkBuddy 切换到 {0}？", str_val(&row["name"]))
                                }
                                "remove" => tr!("从 MeterNest 移除此账号？"),
                                _ => tr!(
                                    "请先在 WorkBuddy 客户端登录此账号，再回到 MeterNest 导入。"
                                ),
                            };
                            text("workbuddy-switch-message", message);
                            let dialog: HtmlDialogElement =
                                id("workbuddy-switch-confirm").unchecked_into();
                            let _ = dialog.show_modal();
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
        if let Some(first) = menu.first_element_child() {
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
    for (node, accept) in [
        ("workbuddy-switch-no", false),
        ("workbuddy-switch-yes", true),
    ] {
        click(&id(node), move || {
            let dialog: HtmlDialogElement = id("workbuddy-switch-confirm").unchecked_into();
            dialog.close();
            if let Some((action, account)) = ACCOUNT_CONFIRM.take().filter(|_| accept) {
                command(action, &account, Value::Null);
            }
        });
    }
    click(&id("accounts-codex"), || provider(false));
    click(&id("accounts-workbuddy"), || provider(true));
    on(&query(".settings-sections"), "scroll", |_| {
        close_menu(false)
    });
    on(&window(), "resize", |_| close_menu(false));
    for (node, action) in [
        ("add-workbuddy-account", "add"),
        ("workbuddy-login-reopen", "reopen"),
        ("workbuddy-login-cancel", "cancel"),
    ] {
        click(&id(node), move || command(action, "", Value::Null));
    }
    click(&id("workbuddy-login-copy"), || {
        let url = id("workbuddy-login-url");
        focus(&url);
        url.unchecked_into::<HtmlInputElement>().select();
        if let Ok(method) = prop(document().as_ref(), "execCommand").dyn_into::<js_sys::Function>()
        {
            if method
                .call1(document().as_ref(), &"copy".into())
                .ok()
                .and_then(|result| result.as_bool())
                == Some(true)
            {
                text("workbuddy-account-message", tr!("已复制授权链接"));
            }
        }
    });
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
