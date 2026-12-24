use super::{error, show_message};
use crate::dom::*;
use serde_json::{json, Value};
use std::cell::RefCell;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use web_sys::HtmlDialogElement;

thread_local! {
    static STATES: RefCell<[Value; 2]> = const { RefCell::new([Value::Null, Value::Null]) };
}
fn work_selected() -> bool {
    get_attr(&id("cp-dialog"), "data-client") == "workbuddy"
}
fn state(work: bool) -> Value {
    STATES.with_borrow(|v| v[work as usize].clone())
}
pub(super) fn dialog() -> HtmlDialogElement {
    id("cp-dialog").unchecked_into()
}
fn set_source(source: &str) {
    attr(&id("cp-source"), "value", source);
    text(
        "cp-source-text",
        id(&format!("cp-source-{source}"))
            .text_content()
            .unwrap_or_default(),
    );
    flag(&id("cp-source-follow"), "aria-pressed", source == "follow");
    flag(&id("cp-source-custom"), "aria-pressed", source == "custom");
}

fn show_sources(open: bool) {
    hidden(&id("cp-source-options"), !open);
    flag(&id("cp-source"), "aria-expanded", open);
}

fn render(work: bool, v: Value) {
    STATES.with_borrow_mut(|states| states[work as usize] = v.clone());
    let prefix = if work { "wp" } else { "cp" };
    let summary = format!("{prefix}-summary");
    let cfg = &v["config"];
    let follow = cfg["follow"] == true;
    let busy = v["busy"] == true;
    let enabled = cfg["enabled"] == true;
    check(&id(&format!("{prefix}-enabled")), enabled);
    disabled(&id(&format!("{prefix}-enabled")), false);
    disabled(&id(&format!("{prefix}-open")), false);
    let msg = str_val(&v["message"]);
    let good = enabled && v["matched"] == true && v["port"] != false;
    class(&id(&summary), "cp-good", good);
    text(
        &summary,
        if !enabled {
            "未启用"
        } else if v["valid"] != true {
            "无可用 HTTP 代理 · 正常启动"
        } else if busy || v["port"] == false {
            msg
        } else if v["running"] != true {
            "从 MeterNest 启动时生效"
        } else if !good {
            "启动参数待确认"
        } else if follow {
            "已配置 · 跟随网络代理"
        } else {
            "已配置 · 自定义代理"
        },
    );
    if work != work_selected() {
        return;
    }
    text(
        "cp-launch",
        if enabled && v["valid"] == true {
            "使用代理启动"
        } else {
            "启动"
        },
    );
    set_source(if follow { "follow" } else { "custom" });
    set_value(
        &id("cp-url"),
        str_val(if follow { &v["network"] } else { &cfg["proxy"] }),
    );
    set_value(&id("cp-bypass"), str_val(&cfg["bypass"]));
    disabled(&id("cp-url"), follow || busy);
    for field in [
        "cp-source",
        "cp-bypass",
        "cp-test",
        "cp-launch",
        "cp-restart",
    ] {
        disabled(&id(field), busy)
    }
    for (key, field, yes, no, unknown) in [
        ("running", "cp-running", "运行中", "未运行", "未知"),
        ("port", "cp-port", "可连接", "不可连接", "未测试"),
        ("matched", "cp-match", "已匹配", "未匹配", "未确认"),
    ] {
        if key == "matched" && v["running"] == false {
            class(&id(field), "cp-good", false);
            text(field, "待启动");
            continue;
        }
        class(&id(field), "cp-good", v[key] == true);
        text(
            field,
            match v[key].as_bool() {
                Some(true) => yes,
                Some(false) => no,
                None => unknown,
            },
        );
    }
    text(
        "cp-result",
        if v["valid"] != true {
            "无可用 HTTP 代理 · 正常启动"
        } else {
            msg
        },
    );
}
fn request(action: &'static str) {
    request_for(work_selected(), action);
}
fn request_for(work: bool, action: &'static str) {
    let prior = state(work);
    let mut cfg = prior["config"].clone();
    if action == "save" {
        if cfg.is_null() {
            return;
        }
        if dialog().open() && work == work_selected() {
            if !is_disabled(&id("cp-url")) {
                cfg["proxy"] = json!(value(&id("cp-url")).trim())
            }
            cfg["follow"] = json!(get_attr(&id("cp-source"), "value") == "follow");

            cfg["bypass"] = json!(value(&id("cp-bypass")));
        }
        cfg["enabled"] = json!(checked(&id(if work { "wp-enabled" } else { "cp-enabled" })));
    }
    let pid = prior["pid"].clone();
    spawn_local(async move {
        match invoke(
            "meternest_client_proxy",
            json!({"action":action,"config":cfg,"pid":pid,"client":if work {"workbuddy"} else {"chatgpt"}}),
        )
        .await
        {
            Ok(v) if work && action == "launch" => {
                if work_selected() { text("cp-result", str_val(&v["message"])); }
            }
            Ok(v) => render(work, v),
            Err(e) => {
                show_message(error(&e));
                if action == "save" {
                    request_for(work, "read")
                }
            }
        }
    })
}
pub fn start() {
    for (work, prefix) in [(false, "cp"), (true, "wp")] {
        request_for(work, "read");
        on(&id(&format!("{prefix}-enabled")), "change", move |_| {
            request_for(work, "save")
        });
        click(&id(&format!("{prefix}-open")), move || {
            attr(
                &id("cp-dialog"),
                "data-client",
                if work { "workbuddy" } else { "chatgpt" },
            );
            text(
                "cp-title",
                if work {
                    "WorkBuddy 代理设置"
                } else {
                    "ChatGPT 代理设置"
                },
            );
            hidden(&id("cp-logo"), work);
            hidden(&id("wp-logo"), !work);
            hidden(&id("cp-confirm"), true);
            show_sources(false);
            render(work, state(work));
            dialog().show();
            id("cp-dialog").set_scroll_top(0);
            request_for(work, "test");
        });
    }
    listen("client-proxy-status", |v| render(false, v));
    listen("workbuddy-proxy-status", |v| render(true, v));
    for name in ["url", "bypass"] {
        on(&id(&format!("cp-{name}")), "change", |_| request("save"));
    }
    click(&id("cp-source"), || {
        show_sources(get_attr(&id("cp-source"), "aria-expanded") != "true");
    });
    for source in ["follow", "custom"] {
        click(&id(&format!("cp-source-{source}")), move || {
            set_source(source);
            show_sources(false);
            focus(&id("cp-source"));
            request("save");
        });
    }
    on(&document(), "click", |event| {
        if event_target(&event).is_some_and(|node| !id("cp-source-picker").contains(Some(&node))) {
            show_sources(false);
        }
    });
    on(&id("cp-dialog"), "cancel", |event| {
        if get_attr(&id("cp-source"), "aria-expanded") == "true" {
            event.prevent_default();
            show_sources(false);
            focus(&id("cp-source"));
        }
    });
    click(&id("cp-test"), || request("test"));
    click(&id("cp-launch"), || {
        let v = state(work_selected());
        if !work_selected()
            && v["config"]["enabled"] == true
            && v["valid"] == true
            && v["running"] == true
            && v["matched"] != true
        {
            hidden(&id("cp-confirm"), false)
        } else {
            request("launch")
        }
    });
    click(&id("cp-cancel"), || hidden(&id("cp-confirm"), true));
    click(&id("cp-restart"), || {
        hidden(&id("cp-confirm"), true);
        request("restart")
    });
}
