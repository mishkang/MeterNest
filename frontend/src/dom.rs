use js_sys::{Array, Date, Function, Object, Promise, Reflect, JSON};
use serde_json::{json, Value};
use wasm_bindgen::{closure::Closure, JsCast, JsValue};
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::{Document, Event, EventTarget, HtmlElement, Node, Window};

pub type El = HtmlElement;

pub fn window() -> Window {
    web_sys::window().expect("WebView window")
}
pub fn document() -> Document {
    window().document().expect("WebView document")
}
pub fn body() -> El {
    document().body().expect("WebView body")
}

pub fn id(value: &str) -> El {
    document()
        .get_element_by_id(value)
        .unwrap_or_else(|| panic!("Element #{value}"))
        .unchecked_into()
}
pub fn query(value: &str) -> El {
    document()
        .query_selector(value)
        .ok()
        .flatten()
        .unwrap_or_else(|| panic!("Element {value}"))
        .unchecked_into()
}
pub fn all(value: &str) -> Vec<El> {
    list(document().query_selector_all(value).unwrap())
}
pub fn children(el: &El, selector: &str) -> Vec<El> {
    list(el.query_selector_all(selector).unwrap())
}
fn list(nodes: web_sys::NodeList) -> Vec<El> {
    (0..nodes.length())
        .filter_map(|i| nodes.item(i))
        .map(JsCast::unchecked_into)
        .collect()
}

pub fn el(tag: &str, class: &str, text: impl AsRef<str>) -> El {
    let node: El = document().create_element(tag).unwrap().unchecked_into();
    if !class.is_empty() {
        node.set_class_name(class);
    }
    if !text.as_ref().is_empty() {
        set_text(&node, text);
    }
    node
}
pub fn set_text(el: &El, value: impl AsRef<str>) {
    el.set_text_content(Some(value.as_ref()));
}
pub fn text(id_value: &str, value: impl AsRef<str>) {
    set_text(&id(id_value), value);
}
pub fn attr(el: &El, key: &str, value: impl AsRef<str>) {
    el.set_attribute(key, value.as_ref()).unwrap();
}
pub fn get_attr(el: &El, key: &str) -> String {
    el.get_attribute(key).unwrap_or_default()
}
pub fn flag(el: &El, key: &str, value: bool) {
    attr(el, key, if value { "true" } else { "false" });
}
pub fn hidden(el: &El, value: bool) {
    el.set_hidden(value);
}
pub fn disabled(el: &El, value: bool) {
    let _ = Reflect::set(el, &"disabled".into(), &value.into());
}
pub fn is_disabled(el: &El) -> bool {
    prop(el, "disabled").as_bool() == Some(true)
}
pub fn checked(el: &El) -> bool {
    prop(el, "checked").as_bool() == Some(true)
}
pub fn check(el: &El, value: bool) {
    let _ = Reflect::set(el, &"checked".into(), &value.into());
}
pub fn value(el: &El) -> String {
    prop(el, "value").as_string().unwrap_or_default()
}
pub fn set_value(el: &El, value: &str) {
    let _ = Reflect::set(el, &"value".into(), &value.into());
}
pub fn style(el: &El, key: &str, value: &str) {
    let _ = el.style().set_property(key, value);
}
pub fn clear(el: &El) {
    el.replace_children_with_node_0();
}
pub fn append(el: &El, nodes: &[El]) {
    for node in nodes {
        el.append_child(node).unwrap();
    }
}
pub fn focus(el: &El) {
    let options = web_sys::FocusOptions::new();
    options.set_prevent_scroll(true);
    let _ = el.focus_with_options(&options);
}
pub fn has_class(el: &El, name: &str) -> bool {
    el.class_list().contains(name)
}
pub fn class(el: &El, name: &str, active: bool) {
    let _ = el.class_list().toggle_with_force(name, active);
}

pub fn on(target: &EventTarget, name: &str, handler: impl FnMut(Event) + 'static) {
    capture(target, name, false, handler);
}

pub fn capture(
    target: &EventTarget,
    name: &str,
    use_capture: bool,
    handler: impl FnMut(Event) + 'static,
) {
    let callback = Closure::<dyn FnMut(Event)>::new(handler);
    let _ = target.add_event_listener_with_callback_and_bool(
        name,
        callback.as_ref().unchecked_ref(),
        use_capture,
    );
    drop(callback.into_js_value());
}

pub fn click(target: &El, mut handler: impl FnMut() + 'static) {
    on(target, "click", move |_| handler());
}
pub fn key(event: &Event) -> String {
    event
        .dyn_ref::<web_sys::KeyboardEvent>()
        .map_or_else(String::new, |e| e.key())
}
pub fn event_target(event: &Event) -> Option<Node> {
    event.target()?.dyn_into().ok()
}

pub fn prop(object: &JsValue, name: &str) -> JsValue {
    Reflect::get(object, &name.into()).unwrap_or(JsValue::UNDEFINED)
}
pub fn global(name: &str) -> JsValue {
    prop(window().as_ref(), name)
}
pub fn windows() -> bool {
    global("meterNestWindows").as_bool() == Some(true)
}
pub fn from_js(js: &JsValue) -> Value {
    JSON::stringify(js)
        .ok()
        .and_then(|s| s.as_string())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null)
}
pub async fn invoke(command: &str, args: Value) -> Result<Value, JsValue> {
    let core = global("__METER_NEST__");
    let method = prop(&core, "invoke").dyn_into::<Function>()?;
    let promise = method
        .call2(&core, &command.into(), &JSON::parse(&args.to_string())?)?
        .dyn_into::<Promise>()?;
    JsFuture::from(promise).await.map(|value| from_js(&value))
}

pub fn send(command: &'static str, args: Value) {
    spawn_local(async move {
        let _ = invoke(command, args).await;
    });
}
pub fn open(url: String) {
    if !url.is_empty() {
        send("codex_monitor_open", json!({ "url": url }));
    }
}

pub fn listen(name: &str, mut handler: impl FnMut(Value) + 'static) {
    let event = global("__METER_NEST__");
    let Ok(method) = prop(&event, "listen").dyn_into::<Function>() else {
        return;
    };
    let listener =
        Closure::<dyn FnMut(JsValue)>::new(move |value| handler(from_js(&prop(&value, "payload"))));
    if let Ok(result) = method.call2(&event, &name.into(), listener.as_ref()) {
        let callback = listener.into_js_value();
        if let Ok(promise) = result.dyn_into::<Promise>() {
            spawn_local(async move {
                if let Ok(stop) = JsFuture::from(promise).await {
                    if let Ok(stop) = stop.dyn_into::<Function>() {
                        on(&window(), "beforeunload", move |_| {
                            let _ = stop.call0(&JsValue::NULL);
                        });
                    }
                }
                drop(callback);
            });
        }
    }
}

pub fn str_val(value: &Value) -> &str {
    value.as_str().unwrap_or("")
}
pub fn fallback<'a>(value: &'a str, alternative: &'a str) -> &'a str {
    if value.is_empty() {
        alternative
    } else {
        value
    }
}
pub fn yes(value: &Value) -> bool {
    value.as_bool() == Some(true)
}
pub fn option_on(value: &Value) -> bool {
    value.as_bool() != Some(false)
}
pub fn number(value: &Value) -> f64 {
    value.as_f64().unwrap_or(0.0)
}
pub fn seq(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
pub fn parse_date(value: &Value) -> f64 {
    value
        .as_f64()
        .unwrap_or_else(|| Date::parse(str_val(value)))
}

pub fn numeric_style(el: &El, property: &str) -> f64 {
    window()
        .get_computed_style(el)
        .ok()
        .flatten()
        .and_then(|style| style.get_property_value(property).ok())
        .and_then(|val| val.trim_end_matches("px").parse().ok())
        .unwrap_or_default()
}

pub fn intl(class: &str, language: &str, options: &[(&str, &str)]) -> Result<Object, JsValue> {
    let constructor = prop(&global("Intl"), class).dyn_into::<Function>()?;
    let opts = Object::new();
    for (name, value) in options {
        let typed = if *name == "hour12" {
            (*value == "true").into()
        } else {
            (*value).into()
        };
        Reflect::set(&opts, &(*name).into(), &typed)?;
    }
    let args = Array::of2(&language.into(), &opts);
    Reflect::construct(&constructor, &args)?.dyn_into::<Object>()
}

pub fn formatted(formatter: &Object, value: JsValue) -> String {
    prop(formatter, "format")
        .dyn_into::<Function>()
        .ok()
        .and_then(|function| function.call1(formatter, &value).ok())
        .and_then(|value| value.as_string())
        .unwrap_or_default()
}
