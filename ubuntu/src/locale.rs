use serde_json::{json, Value};
use std::sync::LazyLock;

static STRINGS: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../app/src/i18n.json")).expect("translation catalog")
});

const LANGUAGES: [&str; 5] = ["en", "fr", "ja", "ko", "zh-Hant"];

pub fn preference_is_valid(value: &str) -> bool {
    matches!(value, "system" | "zh-Hans") || LANGUAGES.contains(&value)
}

pub fn resolve(choice: &str) -> &'static str {
    if choice != "system" {
        return LANGUAGES
            .into_iter()
            .find(|language| *language == choice)
            .unwrap_or("zh-Hans");
    }
    for env in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        let Ok(value) = std::env::var(env) else {
            continue;
        };
        for tag in value.split(':') {
            let tag = tag
                .split('.')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase()
                .replace('_', "-");
            let base = tag.split('-').next().unwrap_or("");
            match base {
                "zh" => {
                    return if ["hant", "tw", "hk", "mo"]
                        .iter()
                        .any(|part| tag.split('-').any(|s| s == *part))
                    {
                        "zh-Hant"
                    } else {
                        "zh-Hans"
                    }
                }
                "en" => return "en",
                "fr" => return "fr",
                "ja" => return "ja",
                "ko" => return "ko",
                _ => {}
            }
        }
    }
    "en"
}

pub fn payload(language: &str) -> Value {
    let mut strings = serde_json::Map::new();
    let column = LANGUAGES
        .iter()
        .position(|candidate| *candidate == language);
    if let Some(column) = column {
        for (key, rows) in STRINGS.as_object().expect("translation table") {
            strings.insert(key.clone(), rows[column].clone());
        }
    }
    for (key, variants) in [
        (
            "关闭后隐藏动态，并停止获取与动态通知",
            [
                "关闭后隐藏动态，并暂停刷新",
                "Hide public updates and pause their refresh",
                "Masque les actualités publiques et suspend leur actualisation",
                "公開情報の表示と更新を停止します",
                "공개 소식을 숨기고 새로고침을 중지합니다",
                "關閉後隱藏動態並暫停更新",
            ],
        ),
        (
            "适用于速览、设置、菜单、通知和错误提示。",
            [
                "适用于速览、设置、菜单和错误提示。",
                "Applies to the overview, settings, menus and errors.",
                "S’applique à l’aperçu, aux réglages, aux menus et aux erreurs.",
                "概要、設定、メニュー、エラー表示に適用されます。",
                "빠른 보기, 설정, 메뉴 및 오류 표시에 적용됩니다.",
                "適用於速覽、設定、選單和錯誤提示。",
            ],
        ),
        (
            "跟随 Windows",
            [
                "跟随 Ubuntu",
                "Follow Ubuntu",
                "Suivre Ubuntu",
                "Ubuntu に従う",
                "Ubuntu 설정 따르기",
                "跟隨 Ubuntu",
            ],
        ),
        (
            "Codex 与 WorkBuddy 的菜单栏额度助手。",
            [
                "Codex 的顶栏额度助手。",
                "Codex quota in the top bar.",
                "Quota Codex dans la barre supérieure.",
                "トップバーで Codex の使用枠を確認。",
                "상단 표시줄의 Codex 한도 도우미입니다.",
                "Codex 的頂欄額度助手。",
            ],
        ),
        (
            "额度与积分，随时可见",
            [
                "随时查看 Codex 额度",
                "Check your Codex quota",
                "Consulter le quota Codex",
                "Codex の使用枠を確認",
                "Codex 한도 확인",
                "隨時查看 Codex 額度",
            ],
        ),
        (
            "在菜单栏查看 Codex 剩余额度与恢复时间，以及 WorkBuddy 积分和模型倍率。",
            [
                "在顶栏查看 Codex 剩余额度与恢复时间。",
                "See Codex quota and reset times from the top bar.",
                "Consultez le quota Codex et ses réinitialisations depuis la barre supérieure.",
                "トップバーから Codex の残り使用枠と更新時刻を表示します。",
                "상단 표시줄에서 Codex 잔여 한도와 초기화 시간을 확인하세요.",
                "在頂欄查看 Codex 剩餘額度與恢復時間。",
            ],
        ),
        (
            "支持 HTTP / HTTPS / SOCKS。WorkBuddy 始终独立直连。",
            [
                "支持 HTTP / HTTPS / SOCKS。",
                "Supports HTTP, HTTPS and SOCKS.",
                "Prend en charge HTTP, HTTPS et SOCKS.",
                "HTTP・HTTPS・SOCKS に対応します。",
                "HTTP, HTTPS, SOCKS를 지원합니다.",
                "支援 HTTP、HTTPS 和 SOCKS。",
            ],
        ),
    ] {
        strings.insert(key.into(), json!(variants[column.map_or(0, |i| i + 1)]));
    }
    json!({"language":language,"strings":strings})
}

pub fn text<'a>(language: &str, key: &'a str) -> &'a str {
    LANGUAGES
        .iter()
        .position(|candidate| *candidate == language)
        .and_then(|column| STRINGS[key][column].as_str())
        .unwrap_or(key)
}
