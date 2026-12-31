pub mod totals;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::LazyLock;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Model {
    pub id: String,
    pub name: String,
    pub credits: String,
    pub icon_url: String,
    pub icon_template: bool,
    pub description: String,
    pub promotions: Vec<Promotion>,
    pub tiers: Vec<Tier>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Promotion {
    pub id: String,
    pub priority: f64,
    pub kind: String,
    pub label: String,
    pub always: bool,
    pub description: String,
    pub schedule: Option<Schedule>,
    pub discount: Option<Discount>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Schedule {
    pub timezone: String,
    pub valid_from: String,
    pub valid_until: String,
    pub daily: Vec<Daily>,
}
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Daily {
    pub start: String,
    pub end: String,
}
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Discount {
    pub factor: Option<f64>,
    pub discounted_credits: String,
    pub display_mode: String,
}
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Tier {
    pub label: String,
    pub description: String,
}
#[derive(Debug, PartialEq, Serialize)]
pub struct Badge {
    pub label: String,
    pub description: String,
    pub kind: &'static str,
}
#[derive(Debug, PartialEq, Serialize)]
pub struct Display {
    pub name: String,
    pub icon_url: String,
    pub icon_template: bool,
    pub description: String,
    pub credits: String,
    pub original: String,
    pub badges: Vec<Badge>,
}

fn seq(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
fn str_val(value: &Value) -> &str {
    value.as_str().unwrap_or("")
}
fn yes(value: &Value) -> bool {
    value.as_bool() == Some(true)
}
fn prefer<'a>(values: &[&'a Value]) -> &'a Value {
    values
        .iter()
        .copied()
        .find(|v| !str_val(v).is_empty())
        .unwrap_or(&Value::Null)
}
fn text(value: &Value, max: usize) -> String {
    str_val(value).trim().chars().take(max).collect()
}
fn has(values: &Value, key: &str) -> bool {
    seq(values).iter().any(|v| v.as_str() == Some(key))
}

pub fn icon_url(value: &str) -> String {
    let value = value.trim();
    static DATA: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)^data:image/(?:svg\+xml|png|jpeg|gif|webp|avif)(?:;[a-z0-9=.+-]+)*,[^\r\n]+",
        )
        .unwrap()
    });
    if value.len() > 131_072 {
        return String::new();
    }
    if DATA.is_match(value) {
        return value.to_owned();
    }
    if value.len() > 4096 {
        return String::new();
    }
    url::Url::parse(value)
        .ok()
        .filter(|url| {
            url.scheme() == "https" && url.username().is_empty() && url.password().is_none()
        })
        .map(|url| url.to_string())
        .unwrap_or_default()
}

fn promotion(value: &Value) -> Option<Promotion> {
    if !value.is_object() || value["enabled"] == false {
        return None;
    }
    let schedule = &value["schedule"];
    let timezone = text(&schedule["timezone"], 80);
    let discount = &value["discount"];
    Some(Promotion {
        id: text(&value["id"], 160),
        priority: value["priority"].as_f64().unwrap_or(0.0),
        kind: text(&value["kind"], 30),
        label: text(prefer(&[&value["badge"]["label"], &value["label"]]), 40),
        always: value["badge"]["display"] == "always" || yes(&value["always"]),
        description: text(
            prefer(&[&value["hover"]["textZh"], &value["description"]]),
            600,
        ),
        schedule: schedule.is_object().then(|| Schedule {
            timezone: if timezone.is_empty() {
                "Asia/Shanghai".to_owned()
            } else {
                timezone
            },
            valid_from: text(&schedule["validFrom"], 50),
            valid_until: text(&schedule["validUntil"], 50),
            daily: seq(&schedule["daily"])
                .iter()
                .take(24)
                .map(|day| Daily {
                    start: text(&day["start"], 5),
                    end: text(&day["end"], 5),
                })
                .collect(),
        }),
        discount: discount.is_object().then(|| Discount {
            factor: discount["factor"].as_f64(),
            discounted_credits: text(&discount["discountedCredits"], 30),
            display_mode: if discount["displayMode"] == "replace" {
                "replace"
            } else {
                "strikethrough"
            }
            .to_owned(),
        }),
    })
}

pub fn normalize(config: &Value) -> Option<Vec<Model>> {
    let models = config["models"].as_array()?;
    if models.len() > 1000 {
        return None;
    }
    let agents = seq(&config["agents"]);
    let cli = agents
        .iter()
        .find(|agent| has(&agent["tags"], "default"))
        .or_else(|| agents.iter().find(|agent| agent["name"] == "cli"))
        .or_else(|| {
            agents
                .iter()
                .find(|agent| !seq(&agent["models"]).is_empty())
        });
    let mut ordered = Vec::new();
    if let Some(cli) = cli {
        for key in seq(&cli["models"]) {
            let keys: Vec<_> =
                if key == "auto" && yes(&config["productFeatures"]["EnableAutoModelTiers"]) {
                    vec!["fast-model", "balanced-model", "deep-model"]
                } else {
                    vec![str_val(key)]
                };
            for key in keys {
                if let Some(model) = models
                    .iter()
                    .find(|model| model["id"] == key || model["name"] == key)
                {
                    ordered.push(model);
                }
            }
        }
    } else {
        ordered.extend(models);
    }
    let paid = seq(&config["productFeaturesConfig"]["ModelRateLimitCap"]["lines"])
        .iter()
        .filter(|line| models.iter().any(|model| model["id"] == line["freeId"]))
        .filter_map(|line| line["paidId"].as_str())
        .collect::<HashSet<_>>();
    let allowed = &config["availableModels"];
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for model in ordered {
        let id = text(&model["id"], 160);
        let lower = id.to_ascii_lowercase();
        if id.is_empty()
            || paid.contains(id.as_str())
            || ["custom:", "custom/", "custom-local:", "custom-local/"]
                .iter()
                .any(|prefix| lower.starts_with(prefix))
            || ["custom", "isCustom", "hidden", "disabled"]
                .iter()
                .any(|key| yes(&model[key]))
            || has(&model["tags"], "custom")
            || !seq(allowed).is_empty() && !has(allowed, &id)
            || !seen.insert(id.clone())
        {
            continue;
        }
        let offers = seq(&config["modelPromotions"])
            .iter()
            .filter(|item| has(&item["modelIds"], str_val(&model["id"])));
        let tiers = seq(&config["modelTiers"])
            .iter()
            .filter(|item| has(&item["modelIds"], str_val(&model["id"])));
        let name = text(&model["name"], 160);
        result.push(Model {
            name: if name.is_empty() { id.clone() } else { name },
            id,
            credits: text(&model["credits"], 30),
            icon_url: icon_url(str_val(&model["iconUrl"])),
            icon_template: yes(&model["iconTemplate"]),
            description: text(
                prefer(&[
                    &model["descriptionZh"],
                    &model["description"],
                    &model["descriptionEn"],
                ]),
                1200,
            ),
            promotions: seq(&model["promotions"])
                .iter()
                .chain(offers)
                .take(30)
                .filter_map(promotion)
                .collect(),
            tiers: seq(&model["tiers"])
                .iter()
                .chain(tiers)
                .filter(|tier| tier.is_object() && tier["enabled"] != false)
                .take(10)
                .map(|tier| Tier {
                    label: text(prefer(&[&tier["badge"]["label"], &tier["label"]]), 40),
                    description: text(
                        prefer(&[&tier["hover"]["textZh"], &tier["description"]]),
                        600,
                    ),
                })
                .collect(),
        });
    }
    Some(result)
}

pub fn multiplier(value: &str) -> Option<f64> {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:[x×]\s*([0-9]+(?:\.[0-9]+)?)|([0-9]+(?:\.[0-9]+)?)\s*[x×])$").unwrap()
    });
    let captures = RE.captures(value.trim())?;
    captures
        .get(1)
        .or_else(|| captures.get(2))?
        .as_str()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

fn minute(value: &str) -> Option<u32> {
    let (hours, minutes) = value.split_once(':')?;
    if !(1..=2).contains(&hours.len())
        || minutes.len() != 2
        || !hours
            .bytes()
            .chain(minutes.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let hours = hours.parse::<u32>().ok()?;
    let minutes = minutes.parse::<u32>().ok()?;
    (hours < 24 && minutes < 60).then_some(hours * 60 + minutes)
}

pub fn active(
    item: &Promotion,
    now: f64,
    parse_time: impl Fn(&str) -> f64,
    local_minute: impl Fn(&str, f64) -> Option<u32>,
) -> bool {
    let Some(schedule) = &item.schedule else {
        return true;
    };
    for (bound, lower) in [(&schedule.valid_from, true), (&schedule.valid_until, false)] {
        if bound.is_empty() {
            continue;
        }
        let time = parse_time(bound);
        if !time.is_finite() || (if lower { now < time } else { now >= time }) {
            return false;
        }
    }
    if schedule.daily.is_empty() {
        return true;
    }
    let Some(now) = local_minute(&schedule.timezone, now) else {
        return false;
    };
    schedule.daily.iter().any(|day| {
        let (Some(start), Some(end)) = (minute(&day.start), minute(&day.end)) else {
            return false;
        };
        start == end
            || if start < end {
                (start..end).contains(&now)
            } else {
                now >= start || now < end
            }
    })
}

fn format(rate: Option<f64>) -> String {
    let Some(rate) = rate else {
        return "—".into();
    };
    let text = rate.to_string();
    let decimals = text.split_once('.').map_or(0, |(_, p)| p.len()).clamp(2, 4);
    format!("{rate:.decimals$}x")
}

pub fn display(
    model: &Model,
    now: f64,
    parse_time: impl Fn(&str) -> f64,
    local_minute: impl Fn(&str, f64) -> Option<u32>,
) -> Display {
    static BLANK_LINES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n[\t ]*\n+").unwrap());
    let mut offers: Vec<_> = model.promotions.iter().collect();
    offers.sort_by(|a, b| b.priority.total_cmp(&a.priority));
    let active_offer = offers
        .iter()
        .copied()
        .find(|promo| active(promo, now, &parse_time, &local_minute));
    let offer = active_offer.or_else(|| offers.first().copied());
    let base = multiplier(&model.credits);
    let mut current = base;
    if let Some(discount) = active_offer
        .filter(|promo| promo.kind == "discount")
        .and_then(|promo| promo.discount.as_ref())
    {
        current = multiplier(&discount.discounted_credits)
            .or_else(|| {
                let factor = discount.factor.filter(|v| (0.0..1.0).contains(v))?;
                Some((base? * factor * 10000.0).round() / 10000.0)
            })
            .or(base);
    }
    let mut badges = Vec::new();
    if let Some(offer) =
        offer.filter(|offer| !offer.label.is_empty() && (active_offer.is_some() || offer.always))
    {
        badges.push(Badge {
            label: offer.label.clone(),
            description: offer.description.clone(),
            kind: "promotion",
        });
    }
    for tier in &model.tiers {
        if !tier.label.is_empty() && !badges.iter().any(|badge| badge.label == tier.label) {
            badges.push(Badge {
                label: tier.label.clone(),
                description: tier.description.clone(),
                kind: "tier",
            });
        }
    }
    let mut descriptions = vec![model.description.as_str()];
    if let Some(offer) = active_offer {
        if !offer.description.is_empty() && !model.description.contains(&offer.description) {
            descriptions.push(&offer.description);
        }
    }
    for badge in &badges {
        if !badge.description.is_empty()
            && !descriptions
                .iter()
                .any(|desc| desc.contains(&badge.description))
        {
            descriptions.push(&badge.description);
        }
    }
    let description = descriptions
        .into_iter()
        .filter(|item| !item.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    Display {
        name: model.name.clone(),
        icon_template: model.icon_template,
        icon_url: icon_url(&model.icon_url),
        description: BLANK_LINES.replace_all(&description, "\n").into_owned(),
        credits: if current.is_some() {
            format(current)
        } else if model.credits.is_empty() {
            "—".into()
        } else {
            model.credits.clone()
        },
        original: if active_offer.is_some_and(|promo| {
            promo
                .discount
                .as_ref()
                .is_none_or(|d| d.display_mode != "replace")
        }) && base != current
        {
            format(base)
        } else {
            String::new()
        },
        badges,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn order_and_overnight_offer_match_desktop_rules() {
        let config = serde_json::json!({
            "models":[{"id":"b","credits":"×1.25"},{"id":"a","credits":"×2"},{"id":"custom:a"}],
            "agents":[{"name":"cli","models":["a","b","custom:a","a"]}],
            "modelPromotions":[{"kind":"discount","modelIds":["b"],"badge":{"label":"折扣"},
                "schedule":{"daily":[{"start":"23:00","end":"02:00"}]},
                "discount":{"factor":0.8}}]
        });
        let models = normalize(&config).unwrap();
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        let offer = display(&models[1], 0.0, |_| f64::NAN, |_, _| Some(0));
        assert_eq!(
            (offer.credits.as_str(), offer.original.as_str()),
            ("1.00x", "1.25x")
        );
        assert_eq!(
            display(&models[1], 0.0, |_| f64::NAN, |_, _| Some(120)).credits,
            "1.25x"
        );
    }
}
