use crate::dom::*;
use js_sys::{Array, Date, Function};
use serde_json::Value;
use wasm_bindgen::JsCast;

pub use meternest_model_rules::{Display, Model};

pub fn items(state: &Value) -> Vec<Model> {
    let data = &state["models"];
    if data["catalog"].is_object() {
        meternest_model_rules::normalize(&data["catalog"]).unwrap_or_default()
    } else {
        serde_json::from_value(data["items"].clone()).unwrap_or_default()
    }
}

pub fn display(model: &Model, now: f64) -> Display {
    meternest_model_rules::display(model, now, Date::parse, local_minute)
}

fn local_minute(zone: &str, time: f64) -> Option<u32> {
    let fmt = intl(
        "DateTimeFormat",
        "en-US",
        &[
            ("timeZone", fallback(zone, "Asia/Shanghai")),
            ("hourCycle", "h23"),
            ("hour", "2-digit"),
            ("minute", "2-digit"),
        ],
    )
    .ok()?;
    let function = prop(&fmt, "formatToParts").dyn_into::<Function>().ok()?;
    let parts = function
        .call1(&fmt, &Date::new(&time.into()))
        .ok()?
        .dyn_into::<Array>()
        .ok()?;
    let read = |kind| {
        parts
            .iter()
            .find(|part| prop(part, "type").as_string().as_deref() == Some(kind))
            .and_then(|part| prop(&part, "value").as_string())?
            .parse::<u32>()
            .ok()
    };
    Some(read("hour")? * 60 + read("minute")?)
}
