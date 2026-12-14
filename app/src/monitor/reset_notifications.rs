use crate::util::{now_ms, parse_time};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum FeedStage {
    Scheduled,
    RollingOut,
    Completed,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum FeedLabel {
    Scheduled,
    RollingOut,
    Pending,
    Unconfirmed,
    Completed,
}

impl FeedLabel {
    fn text(self) -> &'static str {
        match self {
            Self::Scheduled => "预告",
            Self::RollingOut => "进行中",
            Self::Pending => "待确认",
            Self::Unconfirmed => "未确认",
            Self::Completed => "已完成",
        }
    }
}

impl FeedStage {
    pub(super) fn from_feed(stage: &str) -> Option<Self> {
        match stage {
            "scheduled" => Some(Self::Scheduled),
            "rolling_out" => Some(Self::RollingOut),
            "completed" => Some(Self::Completed),
            _ => None,
        }
    }

    fn default_label(self) -> FeedLabel {
        match self {
            Self::Scheduled => FeedLabel::Scheduled,
            Self::RollingOut => FeedLabel::RollingOut,
            Self::Completed => FeedLabel::Completed,
        }
    }

    pub(super) fn display_label(self, record: &Value, now: i64) -> &'static str {
        self.label_at(record, now).text()
    }

    fn label_at(self, record: &Value, now: i64) -> FeedLabel {
        const HOUR: i64 = 3_600_000;
        const DAY: i64 = 24 * HOUR;
        if self == Self::Completed || record["type"] == "policy" {
            return self.default_label();
        }
        let announced = record["announcedAt"].as_str().and_then(parse_time);
        let forecast = &record["forecast"];
        let overdue = if let Some(at) = forecast["at"].as_str().and_then(parse_time) {
            let grace = if forecast["bound"] == "around" { HOUR } else { 0 };
            now > at.saturating_add(grace)
        } else {
            announced.is_some_and(|at| now > at.saturating_add(DAY))
        };
        if overdue {
            return if announced.is_some_and(|at| now < at.saturating_add(7 * DAY)) {
                FeedLabel::Pending
            } else {
                FeedLabel::Unconfirmed
            };
        }
        self.default_label()
    }
}

pub(super) struct FeedNotification {
    pub(super) label: &'static str,
    pub(super) title: String,
    pub(super) summary: String,
}

#[derive(Clone, Default)]
pub(super) struct ResetNotifications {
    stages: BTreeMap<String, FeedStage>,
    labels: BTreeMap<String, BTreeSet<FeedLabel>>,
    initialized: bool,
}

impl ResetNotifications {
    pub(super) fn new(history: Value, cached_records: Option<&[Value]>) -> Self {
        let mut tracker = Self::default();
        match history["version"].as_u64() {
            Some(2 | 3) => {
                if let Ok(stages) = serde_json::from_value(history["stages"].clone()) {
                    tracker.stages = stages;
                    tracker.initialized = true;
                }
            }
            Some(1) => {
                if let Some(ids) = history["ids"].as_array() {
                    tracker.stages.extend(
                        ids.iter()
                            .filter_map(Value::as_str)
                            .filter(|id| !id.is_empty() && id.chars().count() <= 200)
                            .map(|id| (id.to_owned(), FeedStage::Completed)),
                    );
                }
            }
            _ => {}
        }
        tracker.labels = if history["version"] == 3 {
            serde_json::from_value(history["labels"].clone()).unwrap_or_default()
        } else {
            tracker.stages.iter().map(|(id, stage)| {
                (id.clone(), BTreeSet::from([stage.default_label()]))
            }).collect()
        };
        if !tracker.initialized {
            if let Some(records) = cached_records {
                tracker.observe(records, now_ms());
            }
        }
        tracker
    }

    pub(super) fn observe(&mut self, records: &[Value], now: i64) -> Vec<FeedNotification> {
        let mut alerts = Vec::new();
        for record in records {
            let Some(id) = record["id"].as_str().filter(|id| !id.is_empty()) else {
                continue;
            };
            let Some(stage) = record["stage"].as_str().and_then(FeedStage::from_feed) else {
                continue;
            };
            if self.stages.get(id).is_some_and(|previous| *previous > stage) {
                continue;
            }
            self.stages.insert(id.to_owned(), stage);
            let label = stage.label_at(record, now);
            let labels = self.labels.entry(id.to_owned()).or_default();
            let fresh = labels.insert(label);
            // Use the first successful snapshot as a baseline on a fresh install.
            if self.initialized && fresh {
                alerts.push(FeedNotification {
                    label: label.text(),
                    title: record["title"]
                        .as_str()
                        .unwrap_or("Codex 额度动态")
                        .to_owned(),
                    summary: record["summary"].as_str().unwrap_or_default().to_owned(),
                });
            }
        }
        self.initialized = true;
        alerts
    }

    pub(super) fn history(&self) -> Value {
        json!({ "version": 3, "stages": self.stages, "labels": self.labels })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: &str, stage: &str) -> Value {
        json!({ "id": id, "title": id, "stage": stage })
    }

    fn alerts(notifications: Vec<FeedNotification>) -> Vec<(String, &'static str)> {
        notifications
            .into_iter()
            .map(|alert| (alert.title, alert.label))
            .collect()
    }

    #[test]
    fn first_fetch_seeds_history_and_new_records_notify_at_their_current_stage() {
        let mut tracker = ResetNotifications::new(Value::Null, None);
        let historical = record("historical", "completed");
        assert!(tracker.observe(std::slice::from_ref(&historical), 0).is_empty());

        let records = [
            historical,
            record("announcement", "scheduled"),
            record("confirmed", "rolling_out"),
            record("completed", "completed"),
            record("unknown", "unknown"),
        ];
        assert_eq!(
            alerts(tracker.observe(&records, 0)),
            [
                ("announcement".into(), "预告"),
                ("confirmed".into(), "进行中"),
                ("completed".into(), "已完成"),
            ]
        );
        assert!(tracker.observe(&records, 0).is_empty());
    }

    #[test]
    fn advances_each_stage_once_across_restarts_and_stale_snapshots() {
        let initial = [record("a", "scheduled"), record("b", "scheduled")];
        let mut tracker = ResetNotifications::new(Value::Null, Some(&initial));
        let progressed = [record("a", "rolling_out"), record("b", "completed")];
        assert_eq!(
            alerts(tracker.observe(&progressed, 0)),
            [("a".into(), "进行中"), ("b".into(), "已完成")]
        );

        let mut restarted = ResetNotifications::new(tracker.history(), None);
        assert!(restarted.observe(&[], 0).is_empty());
        assert!(restarted.observe(&initial, 0).is_empty());
        assert!(restarted.observe(&progressed, 0).is_empty());
        assert_eq!(
            alerts(restarted.observe(&[record("a", "completed")], 0)),
            [("a".into(), "已完成")]
        );
    }

    #[test]
    fn legacy_completion_history_and_cache_do_not_replay() {
        let legacy = json!({ "version": 1, "ids": ["completed"] });
        let cache = [
            record("waiting", "scheduled"),
            record("completed", "rolling_out"),
        ];
        let mut tracker = ResetNotifications::new(legacy, Some(&cache));
        let records = [
            record("waiting", "completed"),
            record("completed", "completed"),
        ];
        assert_eq!(
            alerts(tracker.observe(&records, 0)),
            [("waiting".into(), "已完成")]
        );
    }

    #[test]
    fn display_status_transitions_notify_once_even_without_a_new_source_stage() {
        let event = json!({
            "id": "next", "title": "next", "stage": "scheduled",
            "announcedAt": "2026-12-02T04:44:12Z",
            "forecast": { "at": "2026-12-03T08:00:00Z", "bound": "before" }
        });
        let at = parse_time("2026-12-03T08:00:00Z").unwrap();
        let week = parse_time("2026-12-09T04:44:12Z").unwrap();
        let mut tracker = ResetNotifications::new(Value::Null, None);
        let records = [event];
        assert!(tracker.observe(&records, at).is_empty());
        assert_eq!(alerts(tracker.observe(&records, at + 1)), [("next".into(), "待确认")]);
        let mut tracker = ResetNotifications::new(tracker.history(), None);
        assert!(tracker.observe(&records, at + 2).is_empty());
        assert_eq!(alerts(tracker.observe(&records, week)), [("next".into(), "未确认")]);
        assert_eq!(alerts(tracker.observe(&[record("next", "completed")], week)), [("next".into(), "已完成")]);
        assert!(tracker.observe(&records, week).is_empty());
    }

    #[test]
    fn notification_labels_follow_the_source_forecast_and_age() {
        let mut event = json!({
            "id": "next", "stage": "scheduled", "type": "usage_reset",
            "announcedAt": "2026-12-02T04:44:12Z",
            "forecast": { "at": "2026-12-03T08:00:00Z", "bound": "before" }
        });
        let stage = FeedStage::Scheduled;
        let forecast = parse_time("2026-12-03T08:00:00Z").unwrap();
        assert_eq!(stage.display_label(&event, forecast), "预告");
        assert_eq!(stage.display_label(&event, forecast + 1), "待确认");
        let one_week = parse_time("2026-12-09T04:44:12Z").unwrap();
        assert_eq!(stage.display_label(&event, one_week), "未确认");
        assert_eq!(FeedStage::Completed.display_label(&event, one_week), "已完成");
        event["forecast"]["bound"] = json!("around");
        assert_eq!(FeedStage::RollingOut.display_label(&event, forecast + 3_600_000), "进行中");
        assert_eq!(FeedStage::RollingOut.display_label(&event, forecast + 3_600_001), "待确认");
        event["forecast"] = Value::Null;
        let announced = parse_time("2026-12-02T04:44:12Z").unwrap();
        assert_eq!(stage.display_label(&event, announced + 86_400_001), "待确认");
        event["type"] = json!("policy");
        assert_eq!(stage.display_label(&event, one_week), "预告");
    }
}
