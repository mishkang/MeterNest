use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum FeedStage {
    Scheduled,
    RollingOut,
    Completed,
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

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Scheduled => "待确认",
            Self::RollingOut => "已确认",
            Self::Completed => "已完成",
        }
    }
}

pub(super) struct FeedNotification {
    pub(super) stage: FeedStage,
    pub(super) title: String,
}

#[derive(Clone, Default)]
pub(super) struct ResetNotifications {
    stages: BTreeMap<String, FeedStage>,
    initialized: bool,
}

impl ResetNotifications {
    pub(super) fn new(history: Value, cached_records: Option<&[Value]>) -> Self {
        let mut tracker = Self::default();
        match history["version"].as_u64() {
            Some(2) => {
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
        if !tracker.initialized {
            if let Some(records) = cached_records {
                tracker.observe(records);
            }
        }
        tracker
    }

    pub(super) fn observe(&mut self, records: &[Value]) -> Vec<FeedNotification> {
        let mut alerts = Vec::new();
        for record in records {
            let Some(id) = record["id"].as_str().filter(|id| !id.is_empty()) else {
                continue;
            };
            let Some(stage) = record["stage"].as_str().and_then(FeedStage::from_feed) else {
                continue;
            };
            if self.stages.get(id).is_some_and(|previous| *previous >= stage) {
                continue;
            }
            self.stages.insert(id.to_owned(), stage);
            // Use the first successful snapshot as a baseline on a fresh install.
            if self.initialized {
                alerts.push(FeedNotification {
                    stage,
                    title: record["title"]
                        .as_str()
                        .unwrap_or("Codex 额度动态")
                        .to_owned(),
                });
            }
        }
        self.initialized = true;
        alerts
    }

    pub(super) fn history(&self) -> Value {
        json!({ "version": 2, "stages": self.stages })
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
            .map(|alert| (alert.title, alert.stage.label()))
            .collect()
    }

    #[test]
    fn first_fetch_seeds_history_and_new_records_notify_at_their_current_stage() {
        let mut tracker = ResetNotifications::new(Value::Null, None);
        let historical = record("historical", "completed");
        assert!(tracker.observe(std::slice::from_ref(&historical)).is_empty());

        let records = [
            historical,
            record("announcement", "scheduled"),
            record("confirmed", "rolling_out"),
            record("completed", "completed"),
            record("unknown", "unknown"),
        ];
        assert_eq!(
            alerts(tracker.observe(&records)),
            [
                ("announcement".into(), "待确认"),
                ("confirmed".into(), "已确认"),
                ("completed".into(), "已完成"),
            ]
        );
        assert!(tracker.observe(&records).is_empty());
    }

    #[test]
    fn advances_each_stage_once_across_restarts_and_stale_snapshots() {
        let initial = [record("a", "scheduled"), record("b", "scheduled")];
        let mut tracker = ResetNotifications::new(Value::Null, Some(&initial));
        let progressed = [record("a", "rolling_out"), record("b", "completed")];
        assert_eq!(
            alerts(tracker.observe(&progressed)),
            [("a".into(), "已确认"), ("b".into(), "已完成")]
        );

        let mut restarted = ResetNotifications::new(tracker.history(), None);
        assert!(restarted.observe(&[]).is_empty());
        assert!(restarted.observe(&initial).is_empty());
        assert!(restarted.observe(&progressed).is_empty());
        assert_eq!(
            alerts(restarted.observe(&[record("a", "completed")])),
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
            alerts(tracker.observe(&records)),
            [("waiting".into(), "已完成")]
        );
    }
}
