use super::{error, show_message};
use crate::dom::*;
use serde_json::{json, Value};
use std::cell::RefCell;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use web_sys::HtmlDialogElement;

thread_local! {static LAST:RefCell<Value>=const{RefCell::new(Value::Null)};}
fn dialog() -> HtmlDialogElement {
    id("cp-dialog").unchecked_into()
}
fn set_source(source: &str) {
    attr(&id("cp-source"), "value", source);
    text("cp-source-text", id(&format!("cp-source-{source}")).text_content().unwrap_or_default());
    flag(&id("cp-source-follow"), "aria-pressed", source == "follow");
    flag(&id("cp-source-custom"), "aria-pressed", source == "custom");
}

fn show_sources(open: bool) {
    hidden(&id("cp-source-options"), !open);
    flag(&id("cp-source"), "aria-expanded", open);
}

fn render(v: Value) {
    let cfg = &v["config"];
    let follow = cfg["follow"] == true;
    let busy = v["busy"] == true;
    let enabled = cfg["enabled"] == true;
    check(&id("cp-enabled"), enabled);
    check(&id("cp-notify"), cfg["notify"] == true);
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
        "cp-notify",
        "cp-test",
        "cp-launch",
        "cp-restart",
    ] {
        disabled(&id(field), busy)
    }
    disabled(&id("cp-enabled"), false);
    let msg = str_val(&v["message"]);
    let good = enabled && v["matched"] == true && v["port"] != false;
    class(&id("cp-summary"), "cp-good", good);
    text(
        "cp-summary",
        if !enabled {
            "未启用"
        } else if v["valid"] != true {
            "请配置 HTTP 代理"
        } else if busy || v["port"] == false {
            msg
        } else if v["running"] != true {
            "等待客户端启动"
        } else if !good {
            "启动参数待确认"
        } else if follow {
            "已配置 · 跟随网络代理"
        } else {
            "已配置 · 自定义代理"
        },
    );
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
            "请配置 HTTP 代理"
        } else {
            msg
        },
    );
    LAST.with_borrow_mut(|last| *last = v);
}
fn request(action: &'static str) {
    let mut cfg = LAST.with_borrow(|v| v["config"].clone());
    if action == "save" {
        if cfg.is_null() {
            return;
        }
        if !is_disabled(&id("cp-url")) {
            cfg["proxy"] = json!(value(&id("cp-url")).trim())
        }
        cfg["follow"] = json!(get_attr(&id("cp-source"), "value") == "follow");
        cfg["enabled"] = json!(checked(&id("cp-enabled")));
        cfg["notify"] = json!(checked(&id("cp-notify")));
        cfg["bypass"] = json!(value(&id("cp-bypass")));
    }
    let pid = LAST.with_borrow(|v| v["pid"].clone());
    spawn_local(async move {
        match invoke(
            "meternest_client_proxy",
            json!({"action":action,"config":cfg,"pid":pid}),
        )
        .await
        {
            Ok(v) => render(v),
            Err(e) => {
                show_message(error(&e));
                if action == "save" {
                    request("read")
                }
            }
        }
    })
}
pub fn start() {
    request("read");
    listen("client-proxy-status", render);
    for name in ["enabled", "url", "bypass", "notify"] {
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
    click(&id("cp-open"), || {
        hidden(&id("cp-confirm"), true);
        show_sources(false);
        let _ = dialog().show_modal();
        request("test");
    });
    click(&id("cp-close"), || dialog().close());
    click(&id("cp-test"), || request("test"));
    click(&id("cp-launch"), || {
        if LAST.with_borrow(|v| v["running"] == true && v["matched"] != true) {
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
