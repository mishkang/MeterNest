mod account_order;
mod accounts;
mod dom;
mod i18n;
mod models;
mod panel;
mod settings;

use dom::*;
use serde_json::json;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(start)]
pub fn start() {
    i18n::init();
    match document()
        .body()
        .and_then(|body| body.get_attribute("data-view"))
        .as_deref()
    {
        Some("panel") => panel::start(),
        Some("settings") => {
            account_order::start();
            settings::start();
        }
        Some("hover") => {
            listen("meternest-locale", i18n::set);
            listen("meternest-hover-updated", |value| {
                for provider in ["codex", "workbuddy"] {
                    let label = id(provider);
                    if let Some(row) = label.closest(".row").ok().flatten() {
                        hidden(&row.unchecked_into(), value.get(provider).is_none());
                    }
                    set_text(&label, i18n::t(str_val(&value[provider])));
                }
                let rect = body().get_bounding_client_rect();
                send(
                    "meternest_hover_fit",
                    json!({
                        "width": rect.width().ceil(), "height": rect.height().ceil()
                    }),
                );
            });
            send("meternest_hover_ready", json!({}));
        }
        _ => {}
    }
}
