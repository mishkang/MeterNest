use crate::dom::{self, *};
use js_sys::Date;
use regex::Regex;
use serde_json::Value;
use std::cell::RefCell;
use std::sync::LazyLock;
use web_sys::Node;

enum TextTarget {
    Text(Node, String),
    Attribute(El, String, String),
}

thread_local! {
    static LOCALE: RefCell<Value> = const { RefCell::new(Value::Null) };
    static STATIC_TEXT: RefCell<Vec<TextTarget>> = const { RefCell::new(Vec::new()) };
}

pub fn init() {
    let root = document().document_element().unwrap();
    let walker = document()
        .create_tree_walker_with_what_to_show(&root, 4)
        .unwrap();
    STATIC_TEXT.with_borrow_mut(|text| {
        while let Ok(Some(node)) = walker.next_node() {
            let Some(parent) = node.parent_element() else {
                continue;
            };
            if parent
                .closest("script, style, [data-language-name]")
                .ok()
                .flatten()
                .is_some()
            {
                continue;
            }
            let raw = node.node_value().unwrap_or_default();
            if raw.chars().any(|c| ('\u{3400}'..='\u{9fff}').contains(&c)) {
                text.push(TextTarget::Text(node, raw));
            }
        }
        for node in all("[aria-label], [title]") {
            for key in ["aria-label", "title"] {
                if let Some(value) = node.get_attribute(key).filter(|value| !value.is_empty()) {
                    text.push(TextTarget::Attribute(node.clone(), key.into(), value));
                }
            }
        }
    });
    set(from_js(&global("meterNestLocale")));
}

pub fn set(value: Value) {
    if value.is_object() {
        LOCALE.replace(value);
    }
    document()
        .document_element()
        .unwrap()
        .set_attribute("lang", &language())
        .unwrap();
    STATIC_TEXT.with_borrow(|all| {
        for target in all {
            match target {
                TextTarget::Text(node, raw) => {
                    let trimmed = raw.trim();
                    node.set_node_value(Some(&raw.replacen(trimmed, &t(trimmed), 1)));
                }
                TextTarget::Attribute(node, key, raw) => attr(node, key, t(raw)),
            }
        }
    });
}

pub fn language() -> String {
    LOCALE.with_borrow(|locale| fallback(str_val(&locale["language"]), "zh-Hans").to_owned())
}
pub fn t(source: &str) -> String {
    LOCALE.with_borrow(|locale| {
        locale["strings"][source]
            .as_str()
            .unwrap_or(source)
            .to_owned()
    })
}
pub fn args(source: &str, values: &[String]) -> String {
    static ARG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{([0-9]+)\}").unwrap());
    ARG.replace_all(&t(source), |m: &regex::Captures| {
        m[1].parse::<usize>()
            .ok()
            .and_then(|index| values.get(index))
            .map_or(m[0].to_owned(), String::clone)
    })
    .into_owned()
}
macro_rules! tr {
    ($key:expr) => { crate::i18n::t($key) };
    ($key:expr, $($arg:expr),+ $(,)?) => { crate::i18n::args($key, &[$($arg.to_string()),+]) };
}
pub(crate) use tr;

pub fn message(source: &str) -> String {
    if source.is_empty() || language() == "zh-Hans" {
        return source.to_owned();
    }
    if let Some((head, tail)) = source.split_once(" 显示上次成功结果，") {
        return format!(
            "{} {}",
            message(head),
            t(&format!("显示上次成功结果，{tail}"))
        );
    }
    let translated = t(source);
    if translated != source {
        return translated;
    }
    for base in ["网站拒绝访问", "网站响应异常"] {
        if let Some(code) = source
            .strip_prefix(&format!("{base}（HTTP "))
            .and_then(|s| s.strip_suffix('）'))
        {
            return tr!(&format!("{base}（HTTP {{0}}）"), t(code));
        }
    }
    source.to_owned()
}

pub fn date_format(ms: f64, options: &[(&str, &str)]) -> String {
    if !ms.is_finite() {
        return t("暂不可用");
    }
    intl("DateTimeFormat", &language(), options)
        .ok()
        .map(|fmt| formatted(&fmt, Date::new(&ms.into()).into()))
        .unwrap_or_default()
}

pub fn credits(value: &Value, exact: bool) -> String {
    let mut options = vec![("maximumFractionDigits", "2")];
    if exact {
        options.push(("minimumFractionDigits", "2"));
    }
    intl("NumberFormat", &language(), &options)
        .ok()
        .map(|fmt| formatted(&fmt, dom::number(value).into()))
        .unwrap_or_default()
}
